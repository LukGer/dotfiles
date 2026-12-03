package inbox

import (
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
	err := updateMark(path, row, func(m *Mark) { m.Unread = now })
	row.Unread = true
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

// Alerts is the unread rows in next with something more urgent than a bot
// review that was not already unread in before.
func Alerts(before, next []Row) []Row {
	seen := map[string]time.Time{}
	for _, r := range before {
		if r.Unread {
			seen[Key(r.PR.Repo, r.PR.Number)] = newest(r.Signals)
		}
	}
	var alerts []Row
	for _, r := range next {
		at, known := seen[Key(r.PR.Repo, r.PR.Number)]
		if r.Unread && r.Signals[0].Kind < BotReview && (!known || newest(r.Signals).After(at)) {
			alerts = append(alerts, r)
		}
	}
	return alerts
}
