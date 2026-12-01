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
		})
	}
}

func TestAlerts(t *testing.T) {
	row := func(number int, unread bool, kind Kind, hour int) Row {
		return Row{PR: PR{Repo: "o/r", Number: number}, Unread: unread, Signals: []Signal{{Kind: kind, At: at(hour)}}}
	}
	before := []Row{row(1, true, Requested, 1), row(2, false, Approved, 1)}
	for _, tc := range []struct {
		name  string
		after Row
		alert bool
	}{
		{"unchanged unread row", row(1, true, Requested, 1), false},
		{"newer signal on an unread row", row(1, true, Requested, 2), true},
		{"read row turned unread", row(2, true, Approved, 2), true},
		{"new review request", row(3, true, Requested, 1), true},
		{"new mention", row(3, true, Mention, 1), true},
		{"new colleague review", row(3, true, ChangesRequested, 1), true},
		{"my checks failing stays quiet", row(3, true, ChecksFailing, 1), false},
		{"a bot review stays quiet", row(3, true, BotReview, 1), false},
		{"a new read row stays quiet", row(3, false, Requested, 1), false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := Alerts(before, []Row{tc.after})
			if (len(got) == 1) != tc.alert {
				t.Fatalf("alerts %+v", got)
			}
		})
	}
}
