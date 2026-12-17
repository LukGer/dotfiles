package main

import (
	"errors"
	"fmt"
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
		switch key {
		case "down":
			msg = tea.KeyMsg{Type: tea.KeyDown}
		case "shift+up":
			msg = tea.KeyMsg{Type: tea.KeyShiftUp}
		case "shift+down":
			msg = tea.KeyMsg{Type: tea.KeyShiftDown}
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
		{inbox.Signal{Kind: inbox.RequestedReviewed, Who: "ada"}, "ada asked for your review; others already reviewed"},
		{inbox.Signal{Kind: inbox.RequestedApproved, Who: "ada"}, "ada asked for your review; already approved"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob"}, "bob replied in your thread"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob", Count: 3}, "bob replied in 3 threads"},
		{inbox.Signal{Kind: inbox.Mention, Who: "bob"}, "bob mentioned you"},
		{inbox.Signal{Kind: inbox.ChangesRequested, Who: "ada"}, "ada requested changes"},
		{inbox.Signal{Kind: inbox.Approved, Who: "ada"}, "ada approved"},
		{inbox.Signal{Kind: inbox.Commented, Who: "ada"}, "ada commented"},
		{inbox.Signal{Kind: inbox.ReadyToMerge}, "Ready to merge"},
		{inbox.Signal{Kind: inbox.ChecksFailing}, "Checks failing"},
		{inbox.Signal{Kind: inbox.Conflict}, "Merge conflict"},
		{inbox.Signal{Kind: inbox.BotReview, Who: "coderabbitai"}, "coderabbitai reviewed"},
	} {
		if got := tc.signal.Text(); got != tc.want {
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

func TestInboxShiftArrowsJumpToUnread(t *testing.T) {
	for _, tc := range []struct {
		name   string
		unread []int
		start  int
		key    string
		want   int
	}{
		{"down skips read rows", []int{1, 4}, 1, "shift+down", 4},
		{"up skips read rows", []int{1, 4}, 4, "shift+up", 1},
		{"down from a read row", []int{1, 4}, 2, "shift+down", 4},
		{"down wraps", []int{2, 4}, 5, "shift+down", 2},
		{"up wraps", []int{2, 4}, 1, "shift+up", 4},
		{"only the selected row is unread", []int{3}, 3, "shift+down", 3},
		{"nothing unread", nil, 3, "shift+up", 3},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var rows []inbox.Row
			for number, kind := range []inbox.Kind{inbox.Requested, inbox.Reply, inbox.Approved, inbox.BotReview, inbox.Conflict} {
				rows = append(rows, inboxRow(number+1, slices.Contains(tc.unread, number+1), inbox.Signal{Kind: kind}))
			}
			m := newTestInbox(t, rows, nil)
			m.Update(m.Init()())
			for m.selected().PR.Number != tc.start {
				keys(m, "down")
			}
			keys(m, tc.key)
			if got := m.selected().PR.Number; got != tc.want {
				t.Fatalf("cursor on #%d, want #%d", got, tc.want)
			}
			if view := ansi.Strip(m.View()); !strings.Contains(view, fmt.Sprintf("o/web#%d", tc.want)) {
				t.Fatalf("pane did not follow the cursor:\n%s", view)
			}
		})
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

func TestInboxReloadsOnlyWhenSomethingMayHaveChanged(t *testing.T) {
	notModified := errors.New("gh api: gh: HTTP 304")
	for _, tc := range []struct {
		name       string
		msg        tea.Msg
		sinceLoad  time.Duration
		etag       string
		checkErr   error
		wantChecks int
		wantReload bool
	}{
		{"refresh key", runes("r"), 0, "", nil, 0, true},
		{"quiet minute", inboxTickMsg{}, time.Minute, `"a"`, notModified, 1, false},
		{"new notification", inboxTickMsg{}, time.Minute, `"b"`, nil, 1, true},
		{"check failed", inboxTickMsg{}, time.Minute, "", errors.New("offline"), 1, true},
		{"sweep for CI and merge state", inboxTickMsg{}, inboxSweep, `"a"`, notModified, 0, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			checks := 0
			m := newTestInbox(t, sampleRows, nil)
			m.gh = func(...string) ([]byte, error) {
				checks++
				return []byte("Etag: " + tc.etag + "\r\n"), tc.checkErr
			}
			m.Update(m.Init()())
			m.tag, m.updated = `"a"`, inboxNow.Add(-tc.sinceLoad)
			if _, cmd := m.Update(tc.msg); !m.loading {
				m.Update(cmd())
			}
			if checks != tc.wantChecks || m.loading != tc.wantReload {
				t.Fatalf("checked %d times, reloading %v", checks, m.loading)
			}
		})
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
	run(m, cmd)
}

// run feeds back what cmd returns, leaving timers, which take longer, unrun.
func run(m *inboxModel, cmd tea.Cmd) {
	if cmd == nil {
		return
	}
	done := make(chan tea.Msg, 1)
	go func() { done <- cmd() }()
	var msg tea.Msg
	select {
	case msg = <-done:
	case <-time.After(100 * time.Millisecond):
		return
	}
	switch next := msg.(type) {
	case nil:
	case tea.BatchMsg:
		for _, cmd := range next {
			run(m, cmd)
		}
	default:
		settle(m, next)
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
		{tea.KeyMsg{Type: tea.KeyCtrlG}, "ghd review o/web 1 --start opencode claude-agent/opus#high"},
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
		{"an approved review request opens the review menu too", inboxRow(1, true, inbox.Signal{Kind: inbox.RequestedApproved, Who: "ada", At: inboxNow}),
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

func TestInboxHideKeySortsRowToBottomAndRestores(t *testing.T) {
	rows := []inbox.Row{
		inboxRow(1, true, inbox.Signal{Kind: inbox.Requested, Who: "ada", At: inboxNow.Add(-2 * time.Hour)}),
		inboxRow(2, true, inbox.Signal{Kind: inbox.Reply, Who: "bob", At: inboxNow.Add(-5 * time.Minute), Count: 3}),
		inboxRow(3, false, inbox.Signal{Kind: inbox.Conflict}),
	}
	rows[0].ThreadID = "99"
	m, r := newActingInbox(t, rows)
	settle(m, runes("h"))
	if !m.rows[0].Hidden || m.rows[0].Unread {
		t.Fatalf("after hide: %+v", m.rows[0])
	}
	if got := m.selected().PR.Number; got != 2 {
		t.Fatalf("cursor on #%d after hiding #1, want #2", got)
	}
	if want := []string{"gh api -X PATCH notifications/threads/99"}; !slices.Equal(r.calls, want) {
		t.Fatalf("calls %q", r.calls)
	}
	view := ansi.Strip(m.View())
	for _, pair := range [][2]string{{"CONVERSATIONS", "HIDDEN"}, {"YOUR PRS", "HIDDEN"}, {"HIDDEN", "#1 "}} {
		a, b := strings.Index(view, pair[0]), strings.Index(view, pair[1])
		if a < 0 || b < 0 || a > b {
			t.Fatalf("expected %q before %q:\n%s", pair[0], pair[1], view)
		}
	}
	// Navigate to hidden row #1 and unhide it.
	for m.selected().PR.Number != 1 {
		keys(m, "down")
	}
	settle(m, runes("h"))
	if m.rows[0].Hidden {
		t.Fatal("second h left the row hidden")
	}
	if got := m.selected().PR.Number; got != 1 {
		t.Fatalf("cursor on #%d after unhiding #1, want #1", got)
	}
	if view := ansi.Strip(m.View()); strings.Contains(view, "HIDDEN") {
		t.Fatalf("HIDDEN section still shown:\n%s", view)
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
	if len(r.calls) != 1 || !strings.Contains(r.calls[0], "notify done 'bob asked for your review' > /dev/tty") {
		t.Fatalf("calls %q", r.calls)
	}
}

func TestInboxSectionsGroupRowsByTier(t *testing.T) {
	approved := inboxRow(4, true, inbox.Signal{Kind: inbox.RequestedApproved, Who: "bob", At: inboxNow})
	rows := []inbox.Row{sampleRows[1], sampleRows[0], sampleRows[2], approved}
	m := newTestInbox(t, rows, nil)
	m.Update(m.Init()())
	view := ansi.Strip(m.View())
	order := []string{"REVIEW REQUESTS", "#1 ", "#4 ", "CONVERSATIONS", "#2 ", "YOUR PRS", "#3 "}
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
		{inbox.Signal{Kind: inbox.RequestedReviewed, Who: "ada"}, "ada · reviewed"},
		{inbox.Signal{Kind: inbox.RequestedApproved, Who: "ada"}, "ada · approved"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob"}, "bob replied"},
		{inbox.Signal{Kind: inbox.Reply, Who: "bob", Count: 3}, "bob replied ×3"},
		{inbox.Signal{Kind: inbox.Mention, Who: "bob"}, "bob mentioned you"},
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

func TestParseReviewWindows(t *testing.T) {
	out := "@1\t\t\t\t\n" +
		"@4\to/web#1\tworking\topenai/gpt-6.2-sol#high\t1764590400\n" +
		"@5\to/web#2\t\tclaude-agent/opus#high\t1764590400\n" +
		"@9\to/web#1\tdone\tclaude-agent/opus#high\t1764590500\n"
	got := parseReviews(out)
	want := map[string]reviewWindow{
		"o/web#1": {ID: "@9", State: "done", Model: "claude-agent/opus#high", Started: time.Unix(1764590500, 0)},
		"o/web#2": {ID: "@5", State: "", Model: "claude-agent/opus#high", Started: time.Unix(1764590400, 0)},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %+v", got)
	}
}

func TestInboxShowsReviewsRunningInTheBackground(t *testing.T) {
	for _, tc := range []struct {
		state, glyph, pane string
	}{
		{"", "⠋", "Review starting · 4m · gpt-6.2-sol"},
		{"working", "⠋", "Review running · 4m · gpt-6.2-sol"},
		{"done", "✓", "Review ready · enter opens it"},
		{"error", "!", "Review failed · enter shows why"},
	} {
		t.Run(tc.state, func(t *testing.T) {
			m, _ := newActingInbox(t, sampleRows)
			m.Update(reviewsMsg{"o/web#1": {ID: "@4", State: tc.state, Model: "openai/gpt-6.2-sol#high", Started: inboxNow.Add(-4 * time.Minute)}})
			view := ansi.Strip(m.View())
			if !strings.Contains(view, tc.glyph+" #1 ") || !strings.Contains(view, tc.pane) {
				t.Fatalf("view:\n%s", view)
			}
		})
	}
}

func TestInboxRanksBackgroundReviewsFirst(t *testing.T) {
	rows := append(slices.Clone(sampleRows), inboxRow(4, false, inbox.Signal{Kind: inbox.BotReview}))
	m, _ := newActingInbox(t, rows)
	keys(m, "down")

	for _, tc := range []struct {
		name    string
		reviews reviewsMsg
		order   []string
	}{
		{
			"ready before starting and running",
			reviewsMsg{"o/web#2": {State: "working"}, "o/web#3": {State: "done"}, "o/web#4": {}},
			[]string{"REVIEWS READY", "#3 ", "REVIEWS RUNNING", "#2 ", "#4 ", "REVIEW REQUESTS", "#1 "},
		},
		{
			"moves up on completion",
			reviewsMsg{"o/web#2": {State: "working"}, "o/web#3": {State: "done"}, "o/web#4": {State: "done"}},
			[]string{"REVIEWS READY", "#3 ", "#4 ", "REVIEWS RUNNING", "#2 ", "REVIEW REQUESTS", "#1 "},
		},
		{
			"returns to regular order when windows close",
			reviewsMsg{},
			[]string{"REVIEW REQUESTS", "#1 ", "CONVERSATIONS", "#2 ", "REVIEWS ON YOUR PRS", "#4 ", "YOUR PRS", "#3 "},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m.Update(tc.reviews)
			view := ansi.Strip(m.View())
			remaining := view
			for _, want := range tc.order {
				_, rest, found := strings.Cut(remaining, want)
				if !found {
					t.Fatalf("%q missing or out of order:\n%s", want, view)
				}
				remaining = rest
			}
			if !strings.Contains(view, "o/web#2 ·") {
				t.Fatalf("selection changed when reviews moved:\n%s", view)
			}
		})
	}
}

func TestInboxSpinnerTurnsOnlyWhileAReviewRuns(t *testing.T) {
	m, _ := newActingInbox(t, sampleRows)
	_, cmd := m.Update(reviewsMsg{"o/web#1": {ID: "@4", State: "working"}})
	if cmd == nil {
		t.Fatal("no spinner started")
	}
	m.Update(spinMsg{})
	if view := ansi.Strip(m.View()); !strings.Contains(view, "⠙ #1 ") {
		t.Fatalf("spinner did not turn:\n%s", view)
	}
	m.Update(reviewsMsg{"o/web#1": {ID: "@4", State: "done"}})
	if _, cmd := m.Update(spinMsg{}); cmd != nil {
		t.Fatal("spinner kept turning after the review finished")
	}
}

func TestInboxEnterOpensTheReviewWindow(t *testing.T) {
	row := sampleRows[0]
	row.ThreadID = "77"
	m, r := newActingInbox(t, []inbox.Row{row})
	m.Update(reviewsMsg{"o/web#1": {ID: "@4", State: "done"}})
	settle(m, tea.KeyMsg{Type: tea.KeyEnter})
	if want := []string{"tmux select-window -t @4", "gh api -X PATCH notifications/threads/77"}; !slices.Equal(r.calls, want) {
		t.Fatalf("calls %q", r.calls)
	}
}

func TestInboxPollsReviewWindowsInsideTmux(t *testing.T) {
	m, _ := newActingInbox(t, sampleRows)
	m.tmux = func(args ...string) ([]byte, error) {
		if strings.Join(args[:2], " ") != "list-windows -F" {
			t.Fatalf("args %q", args)
		}
		return []byte("@4\to/web#2\tworking\tm\t0\n"), nil
	}
	settle(m, reviewPollMsg{})
	if got := m.reviews["o/web#2"].State; got != "working" {
		t.Fatalf("reviews %+v", m.reviews)
	}
}

func TestInboxPreviewKeepsItsScrollUntilTheCursorMoves(t *testing.T) {
	long := slices.Clone(sampleRows)
	for i := range long {
		long[i].PR.Body = strings.Repeat("A line of the PR body.\n\n", 60)
	}
	for _, tc := range []struct {
		name string
		msg  tea.Msg
		kept bool
	}{
		{"review poll", reviewsMsg{"o/web#1": {ID: "@4", State: "working"}}, true},
		{"refresh", inboxRowsMsg{rows: long}, true},
		{"mark read", runes("m"), true},
		{"cursor move", tea.KeyMsg{Type: tea.KeyDown}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := newTestInbox(t, long, nil)
			m.Update(m.Init()())
			m.detail.SetYOffset(10)
			m.Update(tc.msg)
			if kept := m.detail.YOffset == 10; kept != tc.kept {
				t.Fatalf("offset %d after %s", m.detail.YOffset, tc.name)
			}
		})
	}
}
