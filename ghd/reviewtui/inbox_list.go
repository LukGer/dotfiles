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

const (
	readyReviewSection   = -1
	runningReviewSection = 0
	hiddenSection        = 5
)

var sectionTitles = map[int]string{
	readyReviewSection: "Reviews ready", runningReviewSection: "Reviews running",
	1: "Review requests", 2: "Conversations", 3: "Reviews on your PRs", 4: "Your PRs",
	hiddenSection: "Hidden",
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

func (m *inboxModel) section(r *inbox.Row) int {
	switch review, ok := m.review(r); {
	case ok && review.State == "done":
		return readyReviewSection
	case ok && review.active():
		return runningReviewSection
	case r.Hidden:
		return hiddenSection
	default:
		return r.Signals[0].Kind.Tier()
	}
}

type inboxListRow struct {
	index   int
	section int
}

// visible is the rows the list shows, by index into m.rows.
// It orders rows by section, keeping unread first within each.
func (m *inboxModel) visible() []inboxListRow {
	var shown []inboxListRow
	for i := range m.rows {
		r := &m.rows[i]
		if r.Unread || !m.unreadOnly {
			shown = append(shown, inboxListRow{i, m.section(r)})
		}
	}
	slices.SortStableFunc(shown, func(a, b inboxListRow) int {
		return cmp.Compare(a.section, b.section)
	})
	return shown
}

func (m *inboxModel) entries(width int) []listEntry {
	var entries []listEntry
	section, labelWidth := 0, 0
	shown := m.visible()
	for _, row := range shown {
		labelWidth = max(labelWidth, ansi.StringWidth(rowLabel(m.rows[row.index])))
	}
	labelWidth = min(labelWidth, width/3)
	for i, row := range shown {
		if len(entries) == 0 || row.section != section {
			section = row.section
			if len(entries) > 0 {
				entries = append(entries, listEntry{"", -1})
			}
			entries = append(entries, listEntry{accent.Render(strings.ToUpper(sectionTitles[section])), -1})
		}
		entries = append(entries, listEntry{m.oneLine(m.rows[row.index], labelWidth), i})
	}
	return entries
}

// label is a signal in a row's few words; the section heading says the rest.
func label(s inbox.Signal) string {
	switch s.Kind {
	case inbox.Requested, inbox.BotReview:
		return s.Who
	case inbox.RequestedReviewed:
		return s.Who + " · reviewed"
	case inbox.RequestedApproved:
		return s.Who + " · approved"
	case inbox.Reply:
		if s.Count > 1 {
			return fmt.Sprintf("%s replied ×%d", s.Who, s.Count)
		}
		return s.Who + " replied"
	case inbox.Mention:
		return s.Who + " mentioned you"
	case inbox.ChangesRequested:
		return s.Who + ": changes"
	case inbox.Approved, inbox.Commented:
		return s.Who + ": " + s.Kind.String()
	case inbox.Conflict:
		return "conflict"
	}
	return s.Kind.String()
}

func rowLabel(r inbox.Row) string {
	if more := len(r.Signals) - 1; more > 0 {
		return fmt.Sprintf("%s +%d", label(r.Signals[0]), more)
	}
	return label(r.Signals[0])
}

// oneLine is a row as columns: number, what happened, when, then the title.
func (m *inboxModel) oneLine(r inbox.Row, labelWidth int) string {
	dot, style := "  ", dim
	if r.Unread {
		dot, style = accent.Render("● "), lipgloss.NewStyle()
	}
	if review, ok := m.review(&r); ok {
		dot = m.reviewGlyph(review) + " "
	}
	return dot + dim.Render(fmt.Sprintf("#%-6d", r.PR.Number)) + " " +
		style.Render(pad(ansi.Truncate(rowLabel(r), labelWidth, "…"), labelWidth)) + " " +
		dim.Render(fmt.Sprintf("%3s", age(r.Signals[0].At, m.now()))) + "  " +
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
