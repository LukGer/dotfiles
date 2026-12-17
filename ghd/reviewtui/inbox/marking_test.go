package inbox

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestMarkReadAndUnread(t *testing.T) {
	for _, tc := range []struct {
		name     string
		threadID string
		calls    []string
	}{
		{"with a notification thread", "11", []string{"api -X PATCH notifications/threads/11"}},
		{"without one", "", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "marks.json")
			var calls []string
			gh := func(args ...string) ([]byte, error) { calls = append(calls, strings.Join(args, " ")); return nil, nil }
			row := Row{PR: PR{Repo: "o/r", Number: 1, CreatedAt: at(1)}, Signals: []Signal{{Kind: Requested, At: at(1)}}, Unread: true, ThreadID: tc.threadID}

			if err := MarkRead(path, &row, at(2)); err != nil {
				t.Fatal(err)
			}
			if err := ReadOnGitHub(gh, row); err != nil {
				t.Fatal(err)
			}
			if row.Unread || !row.LastRead.Equal(at(2)) || !slices.Equal(calls, tc.calls) {
				t.Fatalf("after read: %+v, calls %v", row, calls)
			}
			marks, _ := LoadMarks(path)
			if again := Build([]PR{row.PR}, map[string]bool{"o/r#1": true}, nil, marks, "me"); again[0].Unread {
				t.Fatal("read mark did not survive a rebuild")
			}

			if err := MarkUnread(path, &row, at(3)); err != nil {
				t.Fatal(err)
			}
			marks, _ = LoadMarks(path)
			if again := Build([]PR{row.PR}, map[string]bool{"o/r#1": true}, nil, marks, "me"); !row.Unread || !again[0].Unread {
				t.Fatal("unread mark did not survive a rebuild")
			}

			if err := MarkHidden(path, &row, at(4)); err != nil {
				t.Fatal(err)
			}
			marks, _ = LoadMarks(path)
			if again := Build([]PR{row.PR}, map[string]bool{"o/r#1": true}, nil, marks, "me"); !row.Hidden || row.Unread || !again[0].Hidden || again[0].Unread {
				t.Fatalf("hidden mark did not survive a rebuild: row=%+v again=%+v", row, again[0])
			}
			// A newer signal after hiding resurfaces the PR as unread.
			withReply := row.PR
			withReply.Threads = []Thread{{Comments: []Comment{said(me, 2, "q"), said(bob, 5, "ping")}}}
			if again := Build([]PR{withReply}, map[string]bool{"o/r#1": true}, nil, marks, "me"); again[0].Hidden || !again[0].Unread {
				t.Fatalf("new signal did not resurface hidden row: %+v", again[0])
			}

			if err := MarkUnhidden(path, &row); err != nil {
				t.Fatal(err)
			}
			marks, _ = LoadMarks(path)
			if again := Build([]PR{row.PR}, map[string]bool{"o/r#1": true}, nil, marks, "me"); row.Hidden || again[0].Hidden {
				t.Fatalf("unhide did not survive a rebuild: row=%+v again=%+v", row, again[0])
			}
		})
	}
}

func TestAlerts(t *testing.T) {
	row := func(number int, unread bool, kind Kind, hour int) Row {
		return Row{PR: PR{Repo: "o/r", Number: number}, Unread: unread, Signals: []Signal{{Kind: kind, At: at(hour)}}}
	}
	readAt := func(r Row, hour int, more ...Signal) Row {
		r.LastRead, r.Signals = at(hour), append(r.Signals, more...)
		return r
	}
	before := []Row{row(1, true, Requested, 1), row(2, false, Approved, 1)}
	for _, tc := range []struct {
		name  string
		after Row
		want  string
	}{
		{"unchanged unread row", row(1, true, Requested, 1), ""},
		{"newer signal on an unread row", row(1, true, Requested, 2), "review requested"},
		{"read row turned unread", readAt(row(2, true, Approved, 2), 1), "approved"},
		{"new review request", row(3, true, Requested, 1), "review requested"},
		{"new mention", row(3, true, Mention, 1), "mention"},
		{"new colleague review", row(3, true, ChangesRequested, 1), "changes requested"},
		{"my checks failing stays quiet", row(3, true, ChecksFailing, 1), ""},
		{"a bot review stays quiet", row(3, true, BotReview, 1), ""},
		{"a new read row stays quiet", readAt(row(3, false, Requested, 1), 2), ""},
		{"a bot review under an old mention stays quiet", readAt(row(3, true, Mention, 1), 2, Signal{Kind: BotReview, At: at(3)}), ""},
		{"failing checks under an old mention stay quiet", readAt(row(3, true, Mention, 1), 2, Signal{Kind: ChecksFailing, At: at(3)}), ""},
		{"a new review under an old mention alerts as the review", readAt(row(3, true, Mention, 1), 2, Signal{Kind: Commented, At: at(3)}), "commented"},
		{"a hidden row stays quiet", func() Row { r := row(3, false, Requested, 5); r.Hidden = true; return r }(), ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var got string
			if alerts := Alerts(before, []Row{tc.after}); len(alerts) > 0 {
				got = alerts[0].Kind.String()
			}
			if got != tc.want {
				t.Fatalf("alert %q, want %q", got, tc.want)
			}
		})
	}
}
