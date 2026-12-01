package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"

	"ghd/reviewtui/inbox"
)

const inboxRefresh = 2 * time.Minute

type inboxRowsMsg struct {
	rows []inbox.Row
	err  error
}

type inboxTickMsg struct{}

// inboxModel is ghd's home screen: the PRs that need you, with what changed
// on the selected one beside them.
type inboxModel struct {
	load       func() ([]inbox.Row, error)
	cachePath  string
	now        func() time.Time
	rows       []inbox.Row
	cursor     int
	unreadOnly bool
	loading    bool
	ticking    bool
	err        error
	updated    time.Time
	detail     viewport.Model
	width      int
	height     int
}

// newInbox starts from the rows cached at cachePath, if any, so the screen is
// never empty while GitHub answers.
func newInbox(load func() ([]inbox.Row, error), cachePath string) *inboxModel {
	m := &inboxModel{load: load, cachePath: cachePath, now: time.Now}
	if data, err := os.ReadFile(cachePath); err == nil {
		json.Unmarshal(data, &m.rows)
	}
	return m
}

func (m *inboxModel) Init() tea.Cmd { return m.reload() }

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

// visible is the rows the list shows, by index into m.rows.
func (m *inboxModel) visible() []int {
	var shown []int
	for i, r := range m.rows {
		if r.Unread || !m.unreadOnly {
			shown = append(shown, i)
		}
	}
	return shown
}

func (m *inboxModel) selected() *inbox.Row {
	shown := m.visible()
	if len(shown) == 0 {
		return nil
	}
	return &m.rows[shown[min(m.cursor, len(shown)-1)]]
}

// show replaces the rows and keeps the cursor on the PR it was on.
func (m *inboxModel) show(rows []inbox.Row) {
	var key string
	if r := m.selected(); r != nil {
		key = inbox.Key(r.PR.Repo, r.PR.Number)
	}
	m.rows = rows
	m.cursor = 0
	for i, at := range m.visible() {
		if inbox.Key(m.rows[at].PR.Repo, m.rows[at].PR.Number) == key {
			m.cursor = i
		}
	}
	m.preview()
}

func (m *inboxModel) save() {
	if data, err := json.Marshal(m.rows); err == nil && os.MkdirAll(filepath.Dir(m.cachePath), 0o755) == nil {
		os.WriteFile(m.cachePath, data, 0o644)
	}
}

func (m *inboxModel) listWidth() int { return m.width * 11 / 20 }

func (m *inboxModel) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		m.width, m.height = msg.Width, msg.Height
		m.detail = viewport.New(max(m.width-m.listWidth()-3, 1), max(m.height-3, 1))
		m.preview()
	case inboxRowsMsg:
		m.loading, m.err = false, msg.err
		if msg.err == nil {
			m.updated = m.now()
			m.show(msg.rows)
			m.save()
		}
		if !m.ticking {
			m.ticking = true
			return m, tea.Tick(inboxRefresh, func(time.Time) tea.Msg { return inboxTickMsg{} })
		}
	case inboxTickMsg:
		m.ticking = false
		return m, m.reload()
	case tea.KeyMsg:
		switch msg.String() {
		case "q", "esc", "ctrl+c":
			return m, tea.Quit
		case "r":
			return m, m.reload()
		case "u":
			m.unreadOnly = !m.unreadOnly
			m.show(m.rows)
		case "up", "k", "down", "j":
			if n := len(m.visible()); n > 0 {
				delta := 1
				if msg.String() == "up" || msg.String() == "k" {
					delta = -1
				}
				m.cursor = (min(m.cursor, n-1) + delta + n) % n
				m.preview()
			}
		default:
			m.detail, _ = m.detail.Update(msg)
		}
	case tea.MouseMsg:
		m.detail, _ = m.detail.Update(msg)
	}
	return m, nil
}

func describe(s inbox.Signal) string {
	switch s.Kind {
	case inbox.Requested:
		return s.Who + " asked for your review"
	case inbox.PushedSinceReview:
		return s.Who + " pushed since your review"
	case inbox.Reply:
		if s.Count > 1 {
			return fmt.Sprintf("%s replied in %d threads", s.Who, s.Count)
		}
		return s.Who + " replied in your thread"
	case inbox.Mention:
		return "You were mentioned"
	case inbox.ChangesRequested:
		return s.Who + " requested changes"
	case inbox.Approved:
		return s.Who + " approved"
	case inbox.Commented:
		return s.Who + " commented"
	case inbox.BotReview:
		return s.Who + " reviewed"
	}
	text := s.Kind.String()
	return strings.ToUpper(text[:1]) + text[1:]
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
		return describe(s) + " · " + when
	}
	return describe(s)
}

// preview fills the pane: what is new since you last read the PR, then the
// PR itself.
func (m *inboxModel) preview() {
	r := m.selected()
	if m.detail.Width == 0 {
		return
	}
	if r == nil {
		m.detail.SetContent(dim.Render("Nothing needs you."))
		return
	}
	var b strings.Builder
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
	m.detail.SetContent(ansi.Wrap(b.String(), m.detail.Width, ""))
	m.detail.GotoTop()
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
	case m.err != nil:
		status = bad.Render(m.err.Error())
	case m.loading:
		status = dim.Render("refreshing…")
	case m.updated.IsZero():
		status = ""
	}

	shown := m.visible()
	height, width := m.detail.Height, m.listWidth()
	var lines []string
	start := max(0, m.cursor-height/2+1)
	for i := start; i < len(shown) && len(lines)+2 <= height; i++ {
		r := m.rows[shown[i]]
		dot, style := "  ", dim
		if r.Unread {
			dot, style = accent.Render("● "), lipgloss.NewStyle()
		}
		first := dot + style.Render(m.signalLine(r.Signals[0]))
		if more := len(r.Signals) - 1; more > 0 {
			first += dim.Render(fmt.Sprintf(" +%d", more))
		}
		second := dim.Render(fmt.Sprintf("  %s#%d %s", repoName(r.PR.Repo), r.PR.Number, r.PR.Title))
		for _, line := range []string{first, second} {
			line = ansi.Truncate(line, width-1, "…")
			if i == m.cursor {
				line = cursorS.Render(ansi.Strip(line) + strings.Repeat(" ", max(0, width-1-ansi.StringWidth(line))))
			}
			lines = append(lines, line)
		}
	}
	if len(shown) == 0 {
		lines = []string{dim.Render("  Nothing needs you.")}
	}
	left := lipgloss.NewStyle().Width(width).Height(height).MaxHeight(height).Render(strings.Join(lines, "\n"))
	body := lipgloss.JoinHorizontal(lipgloss.Top, left, paneView(m.detail))
	footer := "↑/↓ choose · pgup/pgdn scroll · u unread only · r refresh · q quit"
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
	_, err := tea.NewProgram(m, tea.WithAltScreen(), tea.WithMouseCellMotion()).Run()
	return err
}
