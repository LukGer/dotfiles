package inbox

import (
	"slices"
	"time"
)

// MarkRead marks row read in ghd's marks at path. ReadOnGitHub does the same
// on GitHub.
func MarkRead(path string, row *Row, now time.Time) error {
	err := updateMark(path, row, func(m *Mark) { m.Read = now })
	row.Unread, row.LastRead = false, now
	return err
}

// ReadOnGitHub marks row's notification thread read, if it has one.
func ReadOnGitHub(gh Gh, row Row) error {
	if row.ThreadID == "" {
		return nil
	}
	_, err := gh("api", "-X", "PATCH", "notifications/threads/"+row.ThreadID)
	return err
}

// MarkUnread marks row unread in ghd's marks at path, until it is read again.
func MarkUnread(path string, row *Row, now time.Time) error {
	err := updateMark(path, row, func(m *Mark) {
		m.Unread = now
		m.Hidden = time.Time{}
	})
	row.Unread, row.Hidden = true, false
	return err
}

// MarkHidden hides row to the bottom of the inbox until a newer signal arrives,
// and marks it read.
func MarkHidden(path string, row *Row, now time.Time) error {
	at := later(now, newest(row.Signals))
	err := updateMark(path, row, func(m *Mark) {
		m.Hidden = at
		m.Read = at
	})
	row.Hidden, row.Unread, row.LastRead = true, false, at
	return err
}

// MarkUnhidden restores row from Hidden back to its normal inbox section.
func MarkUnhidden(path string, row *Row) error {
	var unreadAfter bool
	err := updateMark(path, row, func(m *Mark) {
		m.Hidden = time.Time{}
		unreadAfter = m.Unread.After(row.LastRead)
	})
	row.Hidden = false
	row.Unread = newest(row.Signals).After(row.LastRead) || unreadAfter
	return err
}

func updateMark(path string, row *Row, change func(*Mark)) error {
	marks, err := LoadMarks(path)
	if err != nil {
		return err
	}
	key := Key(row.PR.Repo, row.PR.Number)
	mark := marks[key]
	change(&mark)
	marks[key] = mark
	return SaveMarks(path, marks)
}

// Alerts is, for each row in next, its most urgent signal more urgent than a
// bot review that is newer than both your last read and what before already
// showed unread. Older signals stay quiet, so a bot review or failing checks
// after a push cannot replay an old mention. Hidden rows never alert.
func Alerts(before, next []Row) []Signal {
	seen := map[string]time.Time{}
	for _, r := range before {
		if r.Unread {
			seen[Key(r.PR.Repo, r.PR.Number)] = newest(r.Signals)
		}
	}
	var alerts []Signal
	for _, r := range next {
		if r.Hidden {
			continue
		}
		since := later(r.LastRead, seen[Key(r.PR.Repo, r.PR.Number)])
		i := slices.IndexFunc(r.Signals, func(s Signal) bool { return s.Kind < BotReview && s.At.After(since) })
		if i >= 0 {
			alerts = append(alerts, r.Signals[i])
		}
	}
	return alerts
}
