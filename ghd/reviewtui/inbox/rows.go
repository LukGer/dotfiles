package inbox

import (
	"fmt"
	"slices"
	"time"
)

// Notification is the part of a GitHub notification thread the inbox reads.
type Notification struct {
	ThreadID   string    `json:"thread_id"`
	Reason     string    `json:"reason"`
	LastReadAt time.Time `json:"last_read_at"`
}

// Mark is what ghd remembers locally about a PR: when you read it here, which
// covers PRs without a notification thread, when you marked it unread, which
// GitHub's API cannot record, and when you hid it to the bottom of the inbox.
type Mark struct {
	Read   time.Time `json:"read,omitzero"`
	Unread time.Time `json:"unread,omitzero"`
	Hidden time.Time `json:"hidden,omitzero"`
}

// Row is one PR in the inbox.
type Row struct {
	PR       PR        `json:"pr"`
	Signals  []Signal  `json:"signals"`
	Unread   bool      `json:"unread"`
	Hidden   bool      `json:"hidden,omitempty"`
	LastRead time.Time `json:"last_read,omitzero"`
	ThreadID string    `json:"thread_id,omitempty"`
}

// Key names a PR across repositories, as "owner/repo#number".
func Key(repo string, number int) string { return fmt.Sprintf("%s#%d", repo, number) }

// Build turns open PRs into inbox rows: hidden PRs last, then bot reviews last,
// then unread first, then the most urgent, then the most recent. PRs with nothing to act on are left out. The maps are
// keyed by Key; requested holds the PRs a search found your review requested on.
func Build(prs []PR, requested map[string]bool, threads map[string]Notification, marks map[string]Mark, viewer string) []Row {
	var rows []Row
	for _, pr := range prs {
		key := Key(pr.Repo, pr.Number)
		thread, mark := threads[key], marks[key]
		signals := Signals(pr, viewer, requested[key], thread.Reason == "mention")
		if len(signals) == 0 {
			continue
		}
		lastRead := later(thread.LastReadAt, mark.Read)
		hidden := !mark.Hidden.IsZero() && !newest(signals).After(mark.Hidden)
		rows = append(rows, Row{
			PR:       pr,
			Signals:  signals,
			Unread:   !hidden && (newest(signals).After(lastRead) || mark.Unread.After(lastRead)),
			Hidden:   hidden,
			LastRead: lastRead,
			ThreadID: thread.ThreadID,
		})
	}
	slices.SortStableFunc(rows, func(a, b Row) int {
		aBot, bBot := a.Signals[0].Kind == BotReview, b.Signals[0].Kind == BotReview
		switch {
		case a.Hidden != b.Hidden:
			if a.Hidden {
				return 1
			}
			return -1
		case aBot != bBot:
			if aBot {
				return 1
			}
			return -1
		case a.Unread != b.Unread:
			if a.Unread {
				return -1
			}
			return 1
		case a.Signals[0].Kind != b.Signals[0].Kind:
			return int(a.Signals[0].Kind - b.Signals[0].Kind)
		}
		return newest(b.Signals).Compare(newest(a.Signals))
	})
	return rows
}

func newest(signals []Signal) time.Time {
	var at time.Time
	for _, s := range signals {
		at = later(at, s.At)
	}
	return at
}

func later(a, b time.Time) time.Time {
	if b.After(a) {
		return b
	}
	return a
}
