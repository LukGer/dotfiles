package main

import (
	_ "embed"
	"encoding/json"
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/textinput"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/ansi"

	"ghd/reviewtui/inbox"
)

const (
	// inboxPoll is GitHub's X-Poll-Interval for notifications.
	inboxPoll = time.Minute
	// inboxSweep reloads anyway, because CI and merge state change without
	// a notification.
	inboxSweep = 5 * time.Minute
)

type inboxRowsMsg struct {
	rows []inbox.Row
	err  error
}

type inboxTickMsg struct{}

type notificationsMsg struct {
	tag string
	err error
}

// reviewWindow is a review running, or waiting to be read, in a hidden tmux
// window that `ghd review --start` opened. State is empty while it starts,
// then working, done or error.
type reviewWindow struct {
	ID, State, Model string
	Started          time.Time
}

const reviewFormat = "#{window_id}\t#{@ghd_review}\t#{@ghd_state}\t#{@ghd_model}\t#{@ghd_started}"

type (
	reviewPollMsg struct{}
	prerenderMsg  struct{ width int }
	reviewsMsg    map[string]reviewWindow
	spinMsg       struct{}
)

var spinner = []string{"⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"}

// parseReviews reads `tmux list-windows -F reviewFormat`, keyed like
// inbox.Key; the newest window of a PR wins.
func parseReviews(out string) map[string]reviewWindow {
	reviews := map[string]reviewWindow{}
	for _, line := range strings.Split(strings.TrimSpace(out), "\n") {
		fields := strings.Split(line, "\t")
		if len(fields) != 5 || fields[1] == "" {
			continue
		}
		started, _ := strconv.ParseInt(fields[4], 10, 64)
		reviews[fields[1]] = reviewWindow{ID: fields[0], State: fields[2], Model: fields[3], Started: time.Unix(started, 0)}
	}
	return reviews
}

func (r reviewWindow) active() bool { return r.State == "" || r.State == "working" }

// inboxDoneMsg reports a finished action; status replaces the header's.
type inboxDoneMsg struct {
	status string
	err    error
	reload bool
}

// inboxKey binds a key to a shell command for the selected PR, with
// {{.RepoName}} and {{.PrNumber}} filled in. They live in keys.json, which the
// tests read too.
type inboxKey struct {
	Key     string `json:"key"`
	Name    string `json:"name"`
	Command string `json:"command"`
}

//go:embed keys.json
var keysJSON []byte

var inboxKeys = func() []inboxKey {
	var keys []inboxKey
	if err := json.Unmarshal(keysJSON, &keys); err != nil {
		panic(err)
	}
	return keys
}()

func (k inboxKey) command(r inbox.Row) string {
	return strings.NewReplacer("{{.RepoName}}", r.PR.Repo, "{{.PrNumber}}", strconv.Itoa(r.PR.Number)).Replace(k.Command)
}

func keyCommand(name string, r inbox.Row) string {
	for _, k := range inboxKeys {
		if k.Key == name {
			return k.command(r)
		}
	}
	panic("no key " + name)
}

var shellSafe = regexp.MustCompile(`^[\w@%+=:,./-]+$`)

func shellQuote(s string) string {
	if shellSafe.MatchString(s) {
		return s
	}
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}

func runShell(command string) error {
	out, err := exec.Command("sh", "-c", command).CombinedOutput()
	if err != nil && len(out) > 0 {
		return fmt.Errorf("%s", strings.TrimSpace(string(out)))
	}
	return err
}

// inboxModel is ghd's home screen: the PRs that need you, with what changed
// on the selected one beside them.
type inboxModel struct {
	load       func() ([]inbox.Row, error)
	shell      func(command string) error
	gh         inbox.Gh
	tmux       inbox.Gh
	reviews    map[string]reviewWindow
	frame      int
	spinning   bool
	marksPath  string
	notify     string
	approval   textinput.Model
	status     string
	cachePath  string
	now        func() time.Time
	rows       []inbox.Row
	cursor     int
	unreadOnly bool
	help       bool
	loading    bool
	ticking    bool
	tag        string
	err        error
	updated    time.Time
	detail     viewport.Model
	previewed  string
	width      int
	height     int
}

// newInbox starts from the rows cached at cachePath, if any, so the screen is
// never empty while GitHub answers.
func newInbox(load func() ([]inbox.Row, error), cachePath string) *inboxModel {
	approval := textinput.New()
	approval.Prompt = ""
	m := &inboxModel{
		load: load, shell: runShell, gh: inbox.RunGh, marksPath: inbox.MarksPath(), notify: "notify",
		approval: approval, cachePath: cachePath, now: time.Now,
	}
	if data, err := os.ReadFile(cachePath); err == nil && json.Unmarshal(data, &m.rows) != nil {
		m.rows = nil
	}
	return m
}

func (m *inboxModel) Init() tea.Cmd {
	if m.tmux == nil {
		return m.reload()
	}
	return tea.Batch(m.reload(), m.pollReviews())
}

func (m *inboxModel) pollReviews() tea.Cmd {
	tmux := m.tmux
	return func() tea.Msg {
		out, err := tmux("list-windows", "-F", reviewFormat)
		if err != nil {
			return reviewsMsg{}
		}
		return reviewsMsg(parseReviews(string(out)))
	}
}

func (m *inboxModel) review(r *inbox.Row) (reviewWindow, bool) {
	if len(m.reviews) == 0 {
		return reviewWindow{}, false
	}
	review, ok := m.reviews[inbox.Key(r.PR.Repo, r.PR.Number)]
	return review, ok
}

func (m *inboxModel) reload() tea.Cmd {
	if m.loading {
		return nil
	}
	m.loading = true
	return func() tea.Msg {
		rows, err := m.load()
		return inboxRowsMsg{rows, err}
	}
}

func (m *inboxModel) tick() tea.Cmd {
	if m.ticking {
		return nil
	}
	m.ticking = true
	return tea.Tick(inboxPoll, func(time.Time) tea.Msg { return inboxTickMsg{} })
}

func (m *inboxModel) checkNotifications() tea.Cmd {
	gh, known := m.gh, m.tag
	return func() tea.Msg {
		tag, err := inbox.NotificationsTag(gh, known)
		return notificationsMsg{tag, err}
	}
}

func (m *inboxModel) selected() *inbox.Row {
	shown := m.visible()
	if len(shown) == 0 {
		return nil
	}
	return &m.rows[shown[min(m.cursor, len(shown)-1)].index]
}

// show replaces the rows and keeps the cursor on the PR it was on.
func (m *inboxModel) show(rows []inbox.Row) {
	selected := m.selected()
	m.rows = rows
	m.restoreSelection(selected)
}

func (m *inboxModel) restoreSelection(selected *inbox.Row) {
	m.cursor = 0
	if selected != nil {
		for i, row := range m.visible() {
			pr := m.rows[row.index].PR
			if pr.Repo == selected.PR.Repo && pr.Number == selected.PR.Number {
				m.cursor = i
				break
			}
		}
	}
	m.preview()
}

func (m *inboxModel) save() { saveInbox(m.cachePath, m.rows) }

func saveInbox(path string, rows []inbox.Row) {
	if data, err := json.Marshal(rows); err == nil && os.MkdirAll(filepath.Dir(path), 0o755) == nil {
		os.WriteFile(path, data, 0o644)
	}
}

func (m *inboxModel) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		m.width, m.height = msg.Width, msg.Height
		m.resize()
		width := m.detail.Width
		return m, tea.Tick(150*time.Millisecond, func(time.Time) tea.Msg { return prerenderMsg{width} })
	case prerenderMsg:
		if msg.width == m.detail.Width {
			return m, m.prerender()
		}
	case inboxRowsMsg:
		m.loading, m.err = false, msg.err
		var cmds []tea.Cmd
		if msg.err == nil {
			if !m.updated.IsZero() {
				cmds = append(cmds, m.alert(inbox.Alerts(m.rows, msg.rows)))
			}
			m.updated = m.now()
			m.show(msg.rows)
			m.save()
			cmds = append(cmds, m.prerender())
		}
		return m, tea.Batch(append(cmds, m.tick())...)
	case inboxTickMsg:
		m.ticking = false
		if m.now().Sub(m.updated) >= inboxSweep {
			return m, m.reload()
		}
		return m, m.checkNotifications()
	case notificationsMsg:
		if msg.err != nil || msg.tag != m.tag {
			m.tag = msg.tag
			return m, m.reload()
		}
		return m, m.tick()
	case reviewPollMsg:
		return m, m.pollReviews()
	case reviewsMsg:
		selected := m.selected()
		m.reviews = msg
		m.restoreSelection(selected)
		var cmds []tea.Cmd
		if m.tmux != nil {
			cmds = append(cmds, tea.Tick(time.Second, func(time.Time) tea.Msg { return reviewPollMsg{} }))
		}
		if !m.spinning && slices.ContainsFunc(slices.Collect(maps.Values(msg)), reviewWindow.active) {
			m.spinning = true
			cmds = append(cmds, spin())
		}
		return m, tea.Batch(cmds...)
	case spinMsg:
		if !slices.ContainsFunc(slices.Collect(maps.Values(m.reviews)), reviewWindow.active) {
			m.spinning = false
			return m, nil
		}
		m.frame++
		return m, spin()
	case inboxDoneMsg:
		m.status = msg.status
		if msg.err != nil {
			m.status = bad.Render(msg.err.Error())
		}
		if msg.reload {
			return m, m.reload()
		}
	case tea.KeyMsg:
		if m.approval.Focused() {
			return m, m.approvalKey(msg)
		}
		m.status = ""
		row := m.selected()
		if row != nil {
			for _, k := range inboxKeys {
				if k.Key == msg.String() {
					return m, m.run(k.command(*row), "")
				}
			}
		}
		switch msg.String() {
		case "q", "esc", "ctrl+c":
			return m, tea.Quit
		case "r":
			return m, m.reload()
		case "?":
			m.help = !m.help
			m.preview()
		case "u":
			m.unreadOnly = !m.unreadOnly
			m.show(m.rows)
		case "enter":
			if row != nil {
				return m, m.open(row)
			}
		case "o":
			if row != nil {
				return m, m.run("open "+shellQuote(row.PR.URL), "")
			}
		case "m":
			if row != nil {
				return m, m.toggleRead(row)
			}
		case "h":
			if row != nil {
				return m, m.toggleHidden(row)
			}
		case "M":
			var reads []tea.Cmd
			for i := range m.rows {
				if m.rows[i].Unread {
					reads = append(reads, m.markRead(&m.rows[i]))
				}
			}
			m.show(m.rows)
			return m, func() tea.Msg {
				for _, read := range reads {
					if msg := read(); msg != nil {
						return msg
					}
				}
				return nil
			}
		case "v":
			if row != nil {
				m.approval.SetValue("")
				return m, m.approval.Focus()
			}
		case "up", "k":
			m.move(-1, anyRow)
		case "down", "j":
			m.move(1, anyRow)
		case "shift+up":
			m.move(-1, unreadRow)
		case "shift+down":
			m.move(1, unreadRow)
		default:
			m.detail, _ = m.detail.Update(msg)
		}
	case tea.MouseMsg:
		m.detail, _ = m.detail.Update(msg)
	}
	return m, nil
}

func anyRow(inbox.Row) bool        { return true }
func unreadRow(row inbox.Row) bool { return row.Unread }

// move puts the cursor on the nearest row that matches in delta's direction,
// wrapping around the list. It stays put when none does.
func (m *inboxModel) move(delta int, matches func(inbox.Row) bool) {
	shown := m.visible()
	n := len(shown)
	next := min(m.cursor, n-1)
	for range n {
		next = (next + delta + n) % n
		if matches(m.rows[shown[next].index]) {
			m.cursor = next
			m.preview()
			return
		}
	}
}

// prerender renders every PR body off the event loop, so moving the cursor
// finds its preview ready.
func (m *inboxModel) prerender() tea.Cmd {
	width := m.detail.Width
	var bodies []string
	for _, row := range m.visible() {
		bodies = append(bodies, m.rows[row.index].PR.Body)
	}
	return func() tea.Msg {
		for _, body := range bodies {
			markdown(body, width)
		}
		return nil
	}
}

// run runs a shell command in the background, then shows status.
func (m *inboxModel) run(command, status string) tea.Cmd {
	shell := m.shell
	return func() tea.Msg { return inboxDoneMsg{status: status, err: shell(command)} }
}

// open acts on the row's most urgent signal: a review asked of you opens the
// review menu, anything else its page on GitHub. Either way it is now read.
func (m *inboxModel) open(row *inbox.Row) tea.Cmd {
	top := row.Signals[0]
	command := "open " + shellQuote(row.PR.URL)
	review, reviewing := m.review(row)
	switch {
	case reviewing:
		command = "tmux select-window -t " + shellQuote(review.ID)
	case top.Kind.Tier() == 1:
		command = keyCommand("f", *row)
	case top.URL != "":
		command = "open " + shellQuote(top.URL)
	}
	readOnGitHub, shell := m.markRead(row), m.shell
	return func() tea.Msg {
		if err := shell(command); err != nil {
			return inboxDoneMsg{err: err}
		}
		return readOnGitHub()
	}
}

// markRead marks row read here at once and returns the command that marks
// it read on GitHub.
func (m *inboxModel) markRead(row *inbox.Row) tea.Cmd {
	if err := inbox.MarkRead(m.marksPath, row, m.now()); err != nil {
		m.status = bad.Render(err.Error())
	}
	m.preview()
	gh, read := m.gh, *row
	return func() tea.Msg {
		if err := inbox.ReadOnGitHub(gh, read); err != nil {
			return inboxDoneMsg{err: err}
		}
		return nil
	}
}

func (m *inboxModel) toggleRead(row *inbox.Row) tea.Cmd {
	if row.Unread {
		return m.markRead(row)
	}
	selected := *row
	if err := inbox.MarkUnread(m.marksPath, row, m.now()); err != nil {
		m.status = bad.Render(err.Error())
	}
	m.restoreSelection(&selected)
	return nil
}

func (m *inboxModel) toggleHidden(row *inbox.Row) tea.Cmd {
	if row.Hidden {
		selected := *row
		if err := inbox.MarkUnhidden(m.marksPath, row); err != nil {
			m.status = bad.Render(err.Error())
		}
		m.save()
		m.restoreSelection(&selected)
		return nil
	}
	wasUnread := row.Unread
	shown := m.visible()
	var next *inbox.Row
	for i, item := range shown {
		if &m.rows[item.index] == row {
			if i+1 < len(shown) {
				candidate := m.rows[shown[i+1].index]
				next = &candidate
			} else if i > 0 {
				candidate := m.rows[shown[i-1].index]
				next = &candidate
			}
			break
		}
	}
	if err := inbox.MarkHidden(m.marksPath, row, m.now()); err != nil {
		m.status = bad.Render(err.Error())
	}
	m.save()
	m.restoreSelection(next)
	if !wasUnread {
		return nil
	}
	gh, hidden := m.gh, *row
	return func() tea.Msg {
		if err := inbox.ReadOnGitHub(gh, hidden); err != nil {
			return inboxDoneMsg{err: err}
		}
		return nil
	}
}

func (m *inboxModel) approvalKey(msg tea.KeyMsg) tea.Cmd {
	switch msg.String() {
	case "esc":
		m.approval.Blur()
		return nil
	case "enter":
		m.approval.Blur()
		row, body, gh := *m.selected(), m.approval.Value(), m.gh
		return func() tea.Msg {
			_, err := gh("pr", "review", strconv.Itoa(row.PR.Number), "-R", row.PR.Repo, "--approve", "--body", body)
			return inboxDoneMsg{status: fmt.Sprintf("Approved %s#%d.", row.PR.Repo, row.PR.Number), err: err, reload: true}
		}
	case "ctrl+c":
		return tea.Quit
	}
	var cmd tea.Cmd
	m.approval, cmd = m.approval.Update(msg)
	return cmd
}

// alert sounds once for rows that newly need you, through ghd's notify. It
// writes to /dev/tty because run captures its output.
func (m *inboxModel) alert(signals []inbox.Signal) tea.Cmd {
	if len(signals) == 0 {
		return nil
	}
	text := signals[0].Text()
	if len(signals) > 1 {
		text = fmt.Sprintf("%d PRs need you", len(signals))
	}
	return m.run(shellQuote(m.notify)+" done "+shellQuote(text)+" > /dev/tty", "")
}

func spin() tea.Cmd {
	return tea.Tick(120*time.Millisecond, func(time.Time) tea.Msg { return spinMsg{} })
}

// reviewGlyph stands in for a row's unread dot while it has a review window.
func (m *inboxModel) reviewGlyph(r reviewWindow) string {
	switch r.State {
	case "done":
		return good.Render("✓")
	case "error":
		return bad.Render("!")
	}
	return accent.Render(spinner[m.frame%len(spinner)])
}

func (m *inboxModel) reviewLine(r reviewWindow) string {
	switch r.State {
	case "done":
		return good.Render("✓ Review ready · enter opens it")
	case "error":
		return bad.Render("! Review failed · enter shows why")
	}
	verb := "running"
	if r.State == "" {
		verb = "starting"
	}
	model := r.Model[strings.LastIndex(r.Model, "/")+1:]
	model, _, _ = strings.Cut(model, "#")
	return accent.Render(fmt.Sprintf("Review %s · %s · %s", verb, age(r.Started, m.now()), model))
}

func age(at, now time.Time) string {
	if at.IsZero() {
		return ""
	}
	switch d := now.Sub(at); {
	case d < time.Minute:
		return "now"
	case d < time.Hour:
		return fmt.Sprintf("%dm", int(d.Minutes()))
	case d < 48*time.Hour:
		return fmt.Sprintf("%dh", int(d.Hours()))
	default:
		return fmt.Sprintf("%dd", int(d.Hours()/24))
	}
}

func (m *inboxModel) signalLine(s inbox.Signal) string {
	if when := age(s.At, m.now()); when != "" {
		return s.Text() + " · " + when
	}
	return s.Text()
}

// preview fills the pane: what is new since you last read the PR, then the
// PR itself.
const inboxHelp = `enter    act on the top signal and mark read
⇧↑ / ⇧↓  previous / next unread PR
m / M    toggle read / mark every PR read
h        hide / unhide PR (sort to bottom)
v        approve with a message
f        review menu
ctrl+g   Opus review
ctrl+t   GPT-6.2 Sol review
c        chat about the PR
E        past reviews
ctrl+o   post findings
D        diff side by side in a new tab
i        description in a new tab
O        open the active deployment
o        open on GitHub
u        unread only
r        refresh
?        back to the PR
q        quit`

func (m *inboxModel) preview() {
	if m.detail.Width == 0 {
		return
	}
	content, shown := m.previewContent()
	offset := m.detail.YOffset
	m.detail.SetContent(content)
	if shown == m.previewed {
		m.detail.SetYOffset(offset)
	} else {
		m.detail.GotoTop()
	}
	m.previewed = shown
}

// previewContent is the pane's text, and which PR or page it shows so a
// refresh of the same one keeps its scroll.
func (m *inboxModel) previewContent() (content, shown string) {
	if m.help {
		return inboxHelp, "help"
	}
	r := m.selected()
	if r == nil {
		return dim.Render("Nothing needs you."), ""
	}
	var b strings.Builder
	if review, ok := m.review(r); ok {
		b.WriteString(m.reviewLine(review) + "\n\n")
	}
	for _, s := range r.Signals {
		if s.At.After(r.LastRead) {
			b.WriteString(accent.Render("● ") + bold.Render(m.signalLine(s)) + "\n")
		} else {
			b.WriteString(dim.Render("  "+m.signalLine(s)) + "\n")
		}
	}
	b.WriteString("\n" + bold.Render(r.PR.Title) + "\n")
	b.WriteString(dim.Render(fmt.Sprintf("%s#%d · %s · %s", r.PR.Repo, r.PR.Number, r.PR.Author.Login, r.PR.Branch)) + "\n")
	b.WriteString(markdown(r.PR.Body, m.detail.Width))
	return ansi.Wrap(b.String(), m.detail.Width, ""), inbox.Key(r.PR.Repo, r.PR.Number)
}

func (m *inboxModel) View() string {
	if m.width == 0 {
		return ""
	}
	unread := 0
	for _, r := range m.rows {
		if r.Unread {
			unread++
		}
	}
	title := fmt.Sprintf("Inbox · %d unread", unread)
	if m.unreadOnly {
		title += " · unread only"
	}
	status := dim.Render("updated " + age(m.updated, m.now()))
	switch {
	case m.approval.Focused():
		r := m.selected()
		status = accent.Render(fmt.Sprintf("Approve %s#%d with: ", r.PR.Repo, r.PR.Number)) + m.approval.View()
	case m.status != "":
		status = m.status
	case m.err != nil:
		status = bad.Render(m.err.Error())
	case m.loading:
		status = dim.Render("refreshing…")
	case m.updated.IsZero():
		status = ""
	}

	body := m.bodyView()
	footer := "enter open · m read/unread · v approve · f review · u unread only · ? keys · q quit"
	if m.approval.Focused() {
		footer = "enter approve · esc cancel"
	}
	header := ansi.Truncate(bold.Render(title)+"  "+status, m.width, "…")
	return strings.Join([]string{header, body, dim.Render(ansi.Truncate(footer, m.width, "…"))}, "\n")
}

func repoName(repo string) string {
	if i := strings.LastIndex(repo, "/"); i >= 0 {
		return repo[i+1:]
	}
	return repo
}

func inboxCachePath() string {
	cache := os.Getenv("XDG_CACHE_HOME")
	if cache == "" {
		home, _ := os.UserHomeDir()
		cache = filepath.Join(home, ".cache")
	}
	return filepath.Join(cache, "ghd", "inbox-rows.json")
}

func runInbox() error {
	m := newInbox(func() ([]inbox.Row, error) { return loadInbox(inbox.RunGh, inbox.MarksPath()) }, inboxCachePath())
	m.notify = filepath.Join(os.Getenv("GHD_LIB"), "notify")
	if os.Getenv("TMUX") != "" {
		m.tmux = func(args ...string) ([]byte, error) { return exec.Command("tmux", args...).Output() }
	}
	_, err := tea.NewProgram(m, tea.WithAltScreen(), tea.WithMouseCellMotion()).Run()
	return err
}
