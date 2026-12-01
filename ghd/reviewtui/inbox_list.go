package main

import (
	"cmp"
	"fmt"
	"slices"
	"strings"

	"github.com/charmbracelet/bubbles/viewport"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"

	"ghd/reviewtui/inbox"
)

var sectionTitles = map[int]string{
	1: "Review requests", 2: "Conversations", 3: "Reviews on your PRs", 4: "Your PRs", 5: "Bots",
}

// listEntry is one line of the list, grouped in sections by tier; row is the index into visible(), or -1
// for a section heading.
type listEntry struct {
	line string
	row  int
}

func (m *inboxModel) resize() {
	m.detail = viewport.New(max(m.width-m.listWidth()-3, 1), max(m.height-2, 1))
	m.preview()
}

func (m *inboxModel) listWidth() int { return m.width * 3 / 5 }

// order lists rows by section, keeping unread first within each.
func (m *inboxModel) order(shown []int) []int {
	slices.SortStableFunc(shown, func(a, b int) int {
		return cmp.Compare(m.rows[a].Signals[0].Kind.Tier(), m.rows[b].Signals[0].Kind.Tier())
	})
	return shown
}

func (m *inboxModel) entries(width int) []listEntry {
	var entries []listEntry
	tier := 0
	for i, at := range m.visible() {
		r := m.rows[at]
		if r.Signals[0].Kind.Tier() != tier {
			tier = r.Signals[0].Kind.Tier()
			if len(entries) > 0 {
				entries = append(entries, listEntry{"", -1})
			}
			entries = append(entries, listEntry{accent.Render(strings.ToUpper(sectionTitles[tier])), -1})
		}
		entries = append(entries, listEntry{m.oneLine(r, width), i})
	}
	return entries
}

// oneLine is a row as columns: number, what happened, when, then the title.
func (m *inboxModel) oneLine(r inbox.Row, width int) string {
	dot, style := "  ", dim
	if r.Unread {
		dot, style = accent.Render("● "), lipgloss.NewStyle()
	}
	signal := describe(r.Signals[0])
	if more := len(r.Signals) - 1; more > 0 {
		signal += fmt.Sprintf(" +%d", more)
	}
	signalWidth := min(34, max(width/3, 16))
	number := fmt.Sprintf("#%-6d", r.PR.Number)
	return dot + dim.Render(number) + " " +
		style.Render(pad(ansi.Truncate(signal, signalWidth, "…"), signalWidth)) + " " +
		dim.Render(fmt.Sprintf("%4s", age(r.Signals[0].At, m.now()))) + "  " +
		style.Render(r.PR.Title)
}

func pad(text string, width int) string {
	return text + strings.Repeat(" ", max(0, width-ansi.StringWidth(text)))
}

func (m *inboxModel) listView() string {
	width, height := m.listWidth(), m.detail.Height
	entries := m.entries(width)
	first := slices.IndexFunc(entries, func(e listEntry) bool { return e.row == m.cursor })
	start := max(0, first-height/2)
	start = max(0, min(start, len(entries)-height))
	var lines []string
	for _, e := range entries[start:min(len(entries), start+height)] {
		line := ansi.Truncate(e.line, width-1, "…")
		if e.row == m.cursor && e.row >= 0 {
			line = cursorS.Render(pad(ansi.Strip(line), width-1))
		}
		lines = append(lines, line)
	}
	if len(entries) == 0 {
		lines = []string{dim.Render("  Nothing needs you.")}
	}
	return lipgloss.NewStyle().Width(width).Height(height).MaxHeight(height).Render(strings.Join(lines, "\n"))
}

func (m *inboxModel) bodyView() string {
	return lipgloss.JoinHorizontal(lipgloss.Top, m.listView(), paneView(m.detail))
}
