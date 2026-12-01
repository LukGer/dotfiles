package main

import (
	"errors"
	"path/filepath"
	"reflect"
	"slices"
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
	for _, want := range []string{"Inbox · 2 unread", "REVIEW REQUESTS", "ada asked for your review", "2h", "Title B", "bob replied ×3", "conflict", "Body of the PR.", "o/web#1 · ada · feat/x"} {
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
	if view := ansi.Strip(m.View()); strings.Contains(view, "#3 ") || !strings.Contains(view, "unread · unread only") {
		t.Fatalf("read row still shown:\n%s", view)
	}
	keys(m, "u")
	if view := ansi.Strip(m.View()); !strings.Contains(view, "#3 ") {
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
	if len(again.rows) != 3 || !reflect.DeepEqual(again.rows[1].Signals, sampleRows[1].Signals) {
		t.Fatalf("cache gave %+v", again.rows)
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

type recorder struct{ calls []string }

func (r *recorder) run(command string) error { r.calls = append(r.calls, command); return nil }

func newActingInbox(t *testing.T, rows []inbox.Row) (*inboxModel, *recorder) {
	t.Helper()
	m := newTestInbox(t, rows, nil)
	r := &recorder{}
	m.shell = r.run
	m.gh = func(args ...string) ([]byte, error) {
		r.calls = append(r.calls, "gh "+strings.Join(args, " "))
		return nil, nil
	}
	m.marksPath = filepath.Join(t.TempDir(), "marks.json")
	m.Update(m.Init()())
	return m, r
}

// settle runs the command an update returned, feeding its message back.
func settle(m *inboxModel, msg tea.Msg) {
	_, cmd := m.Update(msg)
	for cmd != nil {
		next := cmd()
		if _, ok := next.(inboxTickMsg); ok || next == nil {
			return
		}
		_, cmd = m.Update(next)
	}
}

func TestInboxKeysRunTheirCommandsForTheSelectedPR(t *testing.T) {
	for _, tc := range []struct {
		key  tea.KeyMsg
		want string
	}{
		{runes("f"), "tmux run-shell -b 'ghd review o/web 1'"},
		{runes("c"), "ghd open popup ghd chat o/web 1"},
		{runes("D"), "ghd open tab ghd diff o/web 1"},
		{runes("O"), "ghd open popup ghd deployment o/web 1"},
		{tea.KeyMsg{Type: tea.KeyCtrlG}, "ghd open floating ghd review o/web 1 opencode claude-agent/opus#high"},
		{tea.KeyMsg{Type: tea.KeyCtrlO}, "ghd open popup ghd post o/web 1"},
	} {
		t.Run(tc.key.String(), func(t *testing.T) {
			m, r := newActingInbox(t, sampleRows)
			settle(m, tc.key)
			if !slices.Equal(r.calls, []string{tc.want}) {
				t.Fatalf("calls %q", r.calls)
			}
		})
	}
}

func TestInboxEnterActsOnTheTopSignalAndMarksRead(t *testing.T) {
	for _, tc := range []struct {
		name string
		row  inbox.Row
		want string
	}{
		{"review request opens the review menu", inboxRow(1, true, inbox.Signal{Kind: inbox.Requested, Who: "ada", At: inboxNow}),
			"tmux run-shell -b 'ghd review o/web 1'"},
		{"push since review opens the review menu", inboxRow(1, true, inbox.Signal{Kind: inbox.PushedSinceReview, Who: "ada", At: inboxNow}),
			"tmux run-shell -b 'ghd review o/web 1'"},
		{"reply opens its thread", inboxRow(1, true, inbox.Signal{Kind: inbox.Reply, Who: "bob", At: inboxNow, URL: "https://github.com/o/web/pull/1#discussion_r9"}),
			"open 'https://github.com/o/web/pull/1#discussion_r9'"},
		{"review on my PR opens the PR", func() inbox.Row {
			r := inboxRow(1, true, inbox.Signal{Kind: inbox.ChangesRequested, Who: "ada", At: inboxNow})
			r.PR.URL = "https://github.com/o/web/pull/1"
			return r
		}(), "open https://github.com/o/web/pull/1"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tc.row.ThreadID = "77"
			m, r := newActingInbox(t, []inbox.Row{tc.row})
			settle(m, tea.KeyMsg{Type: tea.KeyEnter})
			if want := []string{tc.want, "gh api -X PATCH notifications/threads/77"}; !slices.Equal(r.calls, want) {
				t.Fatalf("calls %q", r.calls)
			}
			if m.selected().Unread {
				t.Fatal("still unread")
			}
		})
	}
}

func TestInboxMarkKeys(t *testing.T) {
	m, _ := newActingInbox(t, sampleRows)
	settle(m, runes("m"))
	if m.rows[0].Unread {
		t.Fatal("m left the row unread")
	}
	settle(m, runes("m"))
	if !m.rows[0].Unread {
		t.Fatal("second m left the row read")
	}
	settle(m, runes("M"))
	for _, r := range m.rows {
		if r.Unread {
			t.Fatalf("M left %d unread", r.PR.Number)
		}
	}
	marks, _ := inbox.LoadMarks(m.marksPath)
	if len(marks) != 2 || marks["o/web#3"] != (inbox.Mark{}) {
		t.Fatalf("marks %v", marks)
	}
}

func TestInboxApproveWithAMessage(t *testing.T) {
	for _, tc := range []struct {
		name  string
		keys  []tea.KeyMsg
		calls []string
	}{
		{"approve", []tea.KeyMsg{runes("v"), runes("Ship it"), {Type: tea.KeyEnter}}, []string{"gh pr review 1 -R o/web --approve --body Ship it"}},
		{"cancel", []tea.KeyMsg{runes("v"), runes("no"), {Type: tea.KeyEsc}, runes("q")}, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, r := newActingInbox(t, sampleRows)
			for _, key := range tc.keys {
				settle(m, key)
			}
			if !slices.Equal(r.calls, tc.calls) {
				t.Fatalf("calls %q", r.calls)
			}
		})
	}
}

func TestInboxTypingInTheApprovalBoxRunsNoShortcut(t *testing.T) {
	m, r := newActingInbox(t, sampleRows)
	settle(m, runes("v"))
	settle(m, runes("f"))
	if len(r.calls) != 0 || !strings.Contains(ansi.Strip(m.View()), "Approve o/web#1") {
		t.Fatalf("calls %q\n%s", r.calls, ansi.Strip(m.View()))
	}
}

func TestInboxAlertsOnlyAfterTheFirstRefresh(t *testing.T) {
	m, r := newActingInbox(t, sampleRows)
	if len(r.calls) != 0 {
		t.Fatalf("first load alerted: %q", r.calls)
	}
	fresh := inboxRow(9, true, inbox.Signal{Kind: inbox.Requested, Who: "bob", At: inboxNow})
	settle(m, inboxRowsMsg{rows: append([]inbox.Row{fresh}, sampleRows...)})
	if len(r.calls) != 1 || !strings.Contains(r.calls[0], "notify done 'bob asked for your review'") {
		t.Fatalf("calls %q", r.calls)
	}
}

func TestInboxSectionsGroupRowsByTier(t *testing.T) {
	rows := []inbox.Row{sampleRows[1], sampleRows[0], sampleRows[2]}
	m := newTestInbox(t, rows, nil)
	m.Update(m.Init()())
	view := ansi.Strip(m.View())
	order := []string{"REVIEW REQUESTS", "#1 ", "CONVERSATIONS", "#2 ", "YOUR PRS", "#3 "}
	at := 0
	for _, want := range order {
		next := strings.Index(view[at:], want)
		if next < 0 {
			t.Fatalf("%q missing or out of order:\n%s", want, view)
		}
		at += next
	}
	if got := m.selected().PR.Number; got != 1 {
		t.Fatalf("cursor starts on #%d, want the first listed", got)
	}
}

func TestInboxRowsUseShortLabels(t *testing.T) {
	for _, tc := range []struct {
		signal inbox.Signal
		want   string
	}{
		{inbox.Signal{Kind: inbox.Requested, Who: "ada"}, "ada"},
		{inbox.Signal{Kind: inbox.PushedSinceReview, Who: "ada"}, "ada pushed"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob"}, "bob replied"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob", Count: 3}, "bob replied ×3"},
		{inbox.Signal{Kind: inbox.Mention}, "mentioned"},
		{inbox.Signal{Kind: inbox.ChangesRequested, Who: "ada"}, "ada: changes"},
		{inbox.Signal{Kind: inbox.Approved, Who: "ada"}, "ada: approved"},
		{inbox.Signal{Kind: inbox.Commented, Who: "ada"}, "ada: commented"},
		{inbox.Signal{Kind: inbox.ReadyToMerge}, "ready to merge"},
		{inbox.Signal{Kind: inbox.ChecksFailing}, "checks failing"},
		{inbox.Signal{Kind: inbox.Conflict}, "conflict"},
		{inbox.Signal{Kind: inbox.BotReview, Who: "coderabbitai"}, "coderabbitai"},
	} {
		if got := label(tc.signal); got != tc.want {
			t.Errorf("%v: %q, want %q", tc.signal.Kind, got, tc.want)
		}
	}
}

func TestInboxFooterShowsAllKeysOnQuestionMark(t *testing.T) {
	m := newTestInbox(t, sampleRows, nil)
	m.Update(m.Init()())
	if view := ansi.Strip(m.View()); strings.Contains(view, "diff side by side") || !strings.Contains(view, "? keys") {
		t.Fatalf("short footer:\n%s", view)
	}
	keys(m, "?")
	if view := ansi.Strip(m.View()); !strings.Contains(view, "diff side by side") || !strings.Contains(view, "active deployment") {
		t.Fatalf("all keys:\n%s", view)
	}
}
