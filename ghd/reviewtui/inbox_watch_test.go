package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"ghd/reviewtui/inbox"
)

func TestInboxWatch(t *testing.T) {
	start := time.Date(2026, 12, 1, 9, 0, 0, 0, time.UTC)
	row := func(number, hour int, thread string) inbox.Row {
		at := start.Add(time.Duration(hour) * time.Hour)
		return inbox.Row{
			PR: inbox.PR{Repo: "o/r", Number: number}, Unread: true, ThreadID: thread,
			Signals: []inbox.Signal{{Kind: inbox.Reply, Who: "ada", At: at}},
		}
	}
	for _, test := range []struct {
		name     string
		commands string
		loads    [][]inbox.Row
		alerts   []string // per line
		unread   []bool   // of the first row, per line
		hidden   []bool   // of the first row, per line
		patched  string
	}{
		{name: "the first rows are no news", loads: [][]inbox.Row{{row(1, 0, "")}}, alerts: []string{""}, unread: []bool{true}},
		{
			name: "a new reply alerts", commands: "reload\n", loads: [][]inbox.Row{{row(1, 0, "")}, {row(1, 0, ""), row(2, 1, "")}},
			alerts: []string{"", "o/r#2 ada replied in your thread"}, unread: []bool{true, true},
		},
		{
			name: "read marks here and on GitHub", commands: "read o/r#1\n", loads: [][]inbox.Row{{row(1, 0, "77")}},
			alerts: []string{"", ""}, unread: []bool{true, false}, patched: "notifications/threads/77",
		},
		{
			name: "unread stays local", commands: "read o/r#1\nunread o/r#1\n", loads: [][]inbox.Row{{row(1, 0, "")}},
			alerts: []string{"", "", ""}, unread: []bool{true, false, true},
		},
		{
			name: "hide marks read on GitHub and unhide restores locally", commands: "hide o/r#1\nunhide o/r#1\n", loads: [][]inbox.Row{{row(1, 0, "88")}},
			alerts: []string{"", "", ""}, unread: []bool{true, false, false}, hidden: []bool{false, true, false}, patched: "notifications/threads/88",
		},
	} {
		t.Run(test.name, func(t *testing.T) {
			var out bytes.Buffer
			var patched []string
			load := 0
			dir := t.TempDir()
			w := &inboxWatch{
				load: func() ([]inbox.Row, error) { load++; return test.loads[load-1], nil },
				gh: func(args ...string) ([]byte, error) {
					patched = append(patched, args[len(args)-1])
					return nil, nil
				},
				marksPath: filepath.Join(dir, "marks.json"), cachePath: filepath.Join(dir, "rows.json"),
				now: func() time.Time { return start.Add(5 * time.Hour) }, out: &out,
			}
			if err := w.run(strings.NewReader(test.commands), nil); err != nil {
				t.Fatal(err)
			}
			lines := strings.Split(strings.TrimSpace(out.String()), "\n")
			if len(lines) != len(test.alerts) {
				t.Fatalf("got %d updates, want %d", len(lines), len(test.alerts))
			}
			for i, line := range lines {
				var update inboxUpdate
				if err := json.Unmarshal([]byte(line), &update); err != nil {
					t.Fatal(err)
				}
				var alerts []string
				for _, a := range update.Alerts {
					alerts = append(alerts, a.Key+" "+a.Text)
				}
				if got := strings.Join(alerts, ", "); got != test.alerts[i] {
					t.Errorf("update %d alerts %q, want %q", i, got, test.alerts[i])
				}
				if update.Rows[0].Unread != test.unread[i] {
					t.Errorf("update %d unread = %v", i, update.Rows[0].Unread)
				}
				if i < len(test.hidden) && update.Rows[0].Hidden != test.hidden[i] {
					t.Errorf("update %d hidden = %v, want %v", i, update.Rows[0].Hidden, test.hidden[i])
				}
			}
			if got := strings.Join(patched, ","); got != test.patched {
				t.Errorf("patched %q, want %q", got, test.patched)
			}
		})
	}
}

func TestInboxWatchReportsAFailedLoadAndGoesOn(t *testing.T) {
	var out bytes.Buffer
	w := &inboxWatch{load: func() ([]inbox.Row, error) { return nil, errors.New("offline") }, cachePath: filepath.Join(t.TempDir(), "rows.json"), now: time.Now, out: &out}
	if err := w.run(strings.NewReader("reload\n"), nil); err != nil {
		t.Fatal(err)
	}
	if got := strings.Count(out.String(), `"error":"offline"`); got != 2 {
		t.Errorf("reported %d failures, want 2: %s", got, out.String())
	}
}
