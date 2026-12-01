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
	UpdatedAt  time.Time `json:"updated_at"`
	LastReadAt time.Time `json:"last_read_at"`
}

// Mark is what ghd remembers locally about a PR: when you read it here, which
// covers PRs without a notification thread, and when you marked it unread,
// which GitHub's API cannot record.
type Mark struct {
	Read   time.Time `json:"read,omitzero"`
	Unread time.Time `json:"unread,omitzero"`
}

// Row is one PR in the inbox.
type Row struct {
	PR       PR        `json:"pr"`
	Signals  []Signal  `json:"signals"`
	Unread   bool      `json:"unread"`
	LastRead time.Time `json:"last_read,omitzero"`
	ThreadID string    `json:"thread_id,omitempty"`
}

// Key names a PR across repositories, as "owner/repo#number".
func Key(repo string, number int) string { return fmt.Sprintf("%s#%d", repo, number) }

// Build turns open PRs into inbox rows: unread first, then the most urgent,
// then the most recent. PRs with nothing to act on are left out. The maps are
// keyed by Key; requested holds the PRs a search found your review requested on.
func Build(prs []PR, requested map[string]bool, threads map[string]Notification, marks map[string]Mark, viewer string) []Row {
	var rows []Row
	for _, pr := range prs {
		key := Key(pr.Repo, pr.Number)
		thread, mark := threads[key], marks[key]
		var mentioned time.Time
		if thread.Reason == "mention" {
			mentioned = thread.UpdatedAt
		}
		signals := Signals(pr, viewer, requested[key], mentioned)
		if len(signals) == 0 {
			continue
		}
		lastRead := later(thread.LastReadAt, mark.Read)
		rows = append(rows, Row{
			PR:       pr,
			Signals:  signals,
			Unread:   newest(signals).After(lastRead) || mark.Unread.After(lastRead),
			LastRead: lastRead,
			ThreadID: thread.ThreadID,
		})
	}
	slices.SortStableFunc(rows, func(a, b Row) int {
		switch {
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
