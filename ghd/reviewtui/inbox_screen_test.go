package main

import (
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/ansi"

	"ghd/reviewtui/inbox"
)

var inboxNow = time.Date(2026, 12, 1, 12, 0, 0, 0, time.UTC)

func inboxRow(number int, unread bool, signal inbox.Signal) inbox.Row {
	return inbox.Row{
		PR:      inbox.PR{Repo: "o/web", Number: number, Title: "Title " + string(rune('A'+number)), Author: inbox.Actor{Login: "ada"}, Branch: "feat/x", Body: "Body of the PR."},
		Signals: []inbox.Signal{signal},
		Unread:  unread,
	}
}

var sampleRows = []inbox.Row{
	inboxRow(1, true, inbox.Signal{Kind: inbox.Requested, Who: "ada", At: inboxNow.Add(-2 * time.Hour)}),
	inboxRow(2, true, inbox.Signal{Kind: inbox.Reply, Who: "bob", At: inboxNow.Add(-5 * time.Minute), Count: 3}),
	inboxRow(3, false, inbox.Signal{Kind: inbox.Conflict}),
}

func newTestInbox(t *testing.T, rows []inbox.Row, err error) *inboxModel {
	t.Helper()
	m := newInbox(func() ([]inbox.Row, error) { return rows, err }, filepath.Join(t.TempDir(), "rows.json"))
	m.now = func() time.Time { return inboxNow }
	m.Update(tea.WindowSizeMsg{Width: 120, Height: 30})
	return m
}

func keys(m tea.Model, keys ...string) {
	for _, key := range keys {
		msg := runes(key)
		if key == "down" {
			msg = tea.KeyMsg{Type: tea.KeyDown}
		}
		m.Update(msg)
	}
}

func TestInboxDescribesEachSignal(t *testing.T) {
	for _, tc := range []struct {
		signal inbox.Signal
		want   string
	}{
		{inbox.Signal{Kind: inbox.Requested, Who: "ada"}, "ada asked for your review"},
		{inbox.Signal{Kind: inbox.PushedSinceReview, Who: "ada"}, "ada pushed since your review"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob"}, "bob replied in your thread"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob", Count: 3}, "bob replied in 3 threads"},
		{inbox.Signal{Kind: inbox.Mention}, "You were mentioned"},
		{inbox.Signal{Kind: inbox.ChangesRequested, Who: "ada"}, "ada requested changes"},
		{inbox.Signal{Kind: inbox.Approved, Who: "ada"}, "ada approved"},
		{inbox.Signal{Kind: inbox.Commented, Who: "ada"}, "ada commented"},
		{inbox.Signal{Kind: inbox.ReadyToMerge}, "Ready to merge"},
		{inbox.Signal{Kind: inbox.ChecksFailing}, "Checks failing"},
		{inbox.Signal{Kind: inbox.Conflict}, "Merge conflict"},
		{inbox.Signal{Kind: inbox.BotReview, Who: "coderabbitai"}, "coderabbitai reviewed"},
	} {
		if got := describe(tc.signal); got != tc.want {
			t.Errorf("%v: %q, want %q", tc.signal.Kind, got, tc.want)
		}
	}
}

func TestInboxAge(t *testing.T) {
	for _, tc := range []struct {
		ago  time.Duration
		want string
	}{
		{30 * time.Second, "now"}, {5 * time.Minute, "5m"}, {3 * time.Hour, "3h"}, {50 * time.Hour, "2d"},
	} {
		if got := age(inboxNow.Add(-tc.ago), inboxNow); got != tc.want {
			t.Errorf("%v: %q", tc.ago, got)
		}
	}
	if got := age(time.Time{}, inboxNow); got != "" {
		t.Errorf("zero time: %q", got)
	}
}

func TestInboxShowsRowsAndTheSelectedPR(t *testing.T) {
	m := newTestInbox(t, sampleRows, nil)
	m.Update(m.Init()())
	view := ansi.Strip(m.View())
	for _, want := range []string{"Inbox · 2 unread", "● ada asked for your review", "2h", "Title B", "bob replied in 3 threads", "Merge conflict", "Body of the PR.", "o/web#1 · ada · feat/x"} {
		if !strings.Contains(view, want) {
			t.Errorf("view lacks %q:\n%s", want, view)
		}
	}
	keys(m, "down")
	if view := ansi.Strip(m.View()); !strings.Contains(view, "o/web#2") {
		t.Errorf("pane did not follow the cursor:\n%s", view)
	}
}

func TestInboxUnreadOnlyToggle(t *testing.T) {
	m := newTestInbox(t, sampleRows, nil)
	m.Update(m.Init()())
	keys(m, "u")
	if view := ansi.Strip(m.View()); strings.Contains(view, "Merge conflict") || !strings.Contains(view, "unread only") {
		t.Fatalf("read row still shown:\n%s", view)
	}
	keys(m, "u")
	if view := ansi.Strip(m.View()); !strings.Contains(view, "Merge conflict") {
		t.Fatalf("read row hidden after toggling back:\n%s", view)
	}
}

func TestInboxRefreshKeepsTheCursorOnItsPR(t *testing.T) {
	m := newTestInbox(t, sampleRows, nil)
	m.Update(m.Init()())
	keys(m, "down")
	m.Update(inboxRowsMsg{rows: []inbox.Row{sampleRows[2], sampleRows[1], sampleRows[0]}})
	if got := m.selected().PR.Number; got != 2 {
		t.Fatalf("cursor on #%d", got)
	}
	m.Update(inboxRowsMsg{rows: []inbox.Row{sampleRows[0]}})
	if got := m.selected().PR.Number; got != 1 {
		t.Fatalf("cursor on #%d after its row left", got)
	}
}

func TestInboxStartsFromTheCacheAndKeepsRowsOnError(t *testing.T) {
	m := newTestInbox(t, sampleRows, nil)
	m.Update(m.Init()())

	again := newInbox(func() ([]inbox.Row, error) { return nil, errors.New("offline") }, m.cachePath)
	again.now = m.now
	again.Update(tea.WindowSizeMsg{Width: 120, Height: 30})
	if len(again.rows) != 3 {
		t.Fatalf("cache gave %d rows", len(again.rows))
	}
	again.Update(again.Init()())
	if view := ansi.Strip(again.View()); !strings.Contains(view, "offline") || !strings.Contains(view, "Title B") {
		t.Fatalf("error hid the cached rows:\n%s", view)
	}
}

func TestInboxReloadsOnRefreshKeyAndTimer(t *testing.T) {
	loads := 0
	m := newInbox(func() ([]inbox.Row, error) { loads++; return sampleRows, nil }, filepath.Join(t.TempDir(), "rows.json"))
	m.Update(m.Init()())
	for _, msg := range []tea.Msg{tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("r")}, inboxTickMsg{}} {
		_, cmd := m.Update(msg)
		if cmd == nil {
			t.Fatalf("%T started no reload", msg)
		}
		m.Update(cmd())
	}
	if loads != 3 {
		t.Fatalf("loaded %d times", loads)
	}
}
