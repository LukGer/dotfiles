package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/charmbracelet/bubbles/cursor"
	"github.com/charmbracelet/bubbles/key"
	"github.com/charmbracelet/bubbles/textarea"
	"github.com/charmbracelet/bubbles/textinput"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

type menuItem struct {
	label, detail, action, model string
}

var defaultFavorites = []string{"openai/gpt-6.2-sol#high", "claude-agent/opus#high"}

var otherModel = menuItem{label: "Other model…", action: "other"}

var actionItems = []menuItem{
	{label: "Past reviews of this PR", action: "past"},
	{label: "Post to GitHub", action: "post"},
	{label: "Chat with PR", action: "chat"},
}

// modelsMsg carries the models `opencode models` lists.
type modelsMsg struct {
	models []string
	err    error
}

func loadModels() tea.Msg {
	out, err := exec.Command("opencode", "models", "--standalone").Output()
	if err != nil {
		return modelsMsg{err: err}
	}
	return modelsMsg{models: strings.Fields(string(out))}
}

func favoritesPath() string {
	config := os.Getenv("XDG_CONFIG_HOME")
	if config == "" {
		home, _ := os.UserHomeDir()
		config = filepath.Join(home, ".config")
	}
	return filepath.Join(config, "ghd", "favorite-models")
}

// baseModel drops the effort variant: openai/gpt-6.2-sol#high is openai/gpt-6.2-sol.
func baseModel(model string) string { return strings.SplitN(model, "#", 2)[0] }

func variant(model string) string {
	if _, effort, ok := strings.Cut(model, "#"); ok {
		return effort
	}
	return ""
}

// menuResult is what `ghd review` reads back from the menu's result file.
type menuResult struct {
	Action       string `json:"action"`
	Model        string `json:"model,omitempty"`
	Instructions string `json:"instructions,omitempty"`
}

type menuModel struct {
	items     []menuItem
	favorites []string
	path      string
	models    []string
	modelsErr error
	starErr   error
	chat      bool
	fast      bool
	cursor    int
	picked    *menuItem
	picking   bool
	filter    textinput.Model
	matches   []string
	match     int
	input     textarea.Model
	result    *menuResult
}

var (
	menuPage = lipgloss.NewStyle().Padding(1, 2)
	inputBox = lipgloss.NewStyle().Border(lipgloss.RoundedBorder()).BorderForeground(lipgloss.Color("6")).Padding(0, 1)
)

const pickerRows = 8

func newMenuModel(favorites string, chat bool) *menuModel {
	filter := textinput.New()
	filter.Prompt = "/ "
	filter.Placeholder = "filter models"
	m := &menuModel{path: favorites, chat: chat, filter: filter, input: newInput("e.g. only review src/api/, skip generated files, focus on concurrency")}
	m.loadFavorites()
	return m
}

// loadFavorites reads one model per line from the favorites file; until the
// file exists, the favorites are the defaults.
func (m *menuModel) loadFavorites() {
	m.favorites = defaultFavorites
	if data, err := os.ReadFile(m.path); err == nil {
		m.favorites = strings.Fields(string(data))
	}
	m.items = nil
	for _, model := range m.favorites {
		m.items = append(m.items, menuItem{label: baseModel(model), detail: variant(model), action: "review", model: model})
	}
	m.items = append(m.items, otherModel)
	if !m.chat {
		m.items = append(m.items, actionItems...)
	}
}

func (m *menuModel) favorite(model string) int {
	return slices.IndexFunc(m.favorites, func(f string) bool { return baseModel(f) == model })
}

func (m *menuModel) toggleFavorite(model string) error {
	favorites := slices.Clone(m.favorites)
	if i := m.favorite(model); i >= 0 {
		favorites = slices.Delete(favorites, i, i+1)
	} else {
		favorites = append(favorites, model)
	}
	if err := os.MkdirAll(filepath.Dir(m.path), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(m.path, []byte(strings.Join(favorites, "\n")+"\n"), 0o600); err != nil {
		return err
	}
	m.loadFavorites()
	return nil
}

// newInput is a free-text box that submits on enter and breaks lines on alt+enter.
func newInput(placeholder string) textarea.Model {
	input := textarea.New()
	input.Placeholder = placeholder
	input.ShowLineNumbers = false
	input.Prompt = ""
	input.CharLimit = 0
	input.SetHeight(5)
	input.Cursor.SetMode(cursor.CursorStatic)
	input.FocusedStyle.CursorLine = lipgloss.NewStyle()
	input.FocusedStyle.Placeholder = dim
	input.KeyMap.InsertNewline = key.NewBinding(key.WithKeys("alt+enter", "ctrl+j"))
	return input
}

func inputWidth(width int) int {
	return max(width-menuPage.GetHorizontalFrameSize()-inputBox.GetHorizontalFrameSize(), 20)
}

// choiceRow is one numbered option of a list, highlighted under the cursor.
func choiceRow(i int, active bool, label string) string {
	pointer, number, style := "  ", dim, lipgloss.NewStyle()
	if active {
		pointer, number, style = accent.Render("› "), accent, accent.Bold(true)
	}
	return pointer + number.Render(fmt.Sprint(i+1)) + "  " + style.Render(label)
}

// fastModel is the model's -fast sibling when OpenCode lists one.
func (m *menuModel) fastModel(model string) string {
	fast := baseModel(model) + "-fast"
	if !slices.Contains(m.models, fast) {
		return ""
	}
	if effort := variant(model); effort != "" {
		return fast + "#" + effort
	}
	return fast
}

func (m *menuModel) model(model string) string {
	if fast := m.fastModel(model); m.fast && fast != "" {
		return fast
	}
	return model
}

func (m *menuModel) detail(item menuItem) string {
	if !m.fast || item.model == "" {
		return item.detail
	}
	fast := "no fast mode"
	if m.fastModel(item.model) != "" {
		fast = "fast"
	}
	return strings.TrimPrefix(item.detail+" · "+fast, " · ")
}

func (m *menuModel) Init() tea.Cmd { return loadModels }

func (m *menuModel) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		m.input.SetWidth(inputWidth(msg.Width))
		m.filter.Width = inputWidth(msg.Width)
	case modelsMsg:
		m.models, m.modelsErr = msg.models, msg.err
		m.matchModels()
	case tea.KeyMsg:
		switch {
		case m.picked != nil:
			return m.instructionsKey(msg)
		case m.picking:
			return m.pickerKey(msg)
		}
		return m.listKey(msg)
	}
	return m, nil
}

func (m *menuModel) listKey(msg tea.KeyMsg) (tea.Model, tea.Cmd) {
	switch key := msg.String(); key {
	case "q", "esc", "ctrl+c":
		return m, tea.Quit
	case "up", "k":
		m.cursor = (m.cursor + len(m.items) - 1) % len(m.items)
	case "down", "j":
		m.cursor = (m.cursor + 1) % len(m.items)
	case "enter":
		return m.choose(m.cursor)
	case "f":
		m.fast = !m.fast
	default:
		if n, err := strconv.Atoi(key); err == nil && n >= 1 && n <= len(m.items) {
			return m.choose(n - 1)
		}
	}
	return m, nil
}

func (m *menuModel) choose(i int) (tea.Model, tea.Cmd) {
	m.cursor = i
	switch item := m.items[i]; item.action {
	case "other":
		m.picking = true
		return m, m.filter.Focus()
	case "review":
		return m.pick(item)
	default:
		m.result = &menuResult{Action: item.action}
		return m, tea.Quit
	}
}

// pick starts a chat with the model, or asks for the review's instructions.
func (m *menuModel) pick(item menuItem) (tea.Model, tea.Cmd) {
	if m.chat {
		m.result = &menuResult{Action: "chat", Model: m.model(item.model)}
		return m, tea.Quit
	}
	m.picked = &item
	return m, m.input.Focus()
}

// matchModels keeps the models that contain every word of the filter.
func (m *menuModel) matchModels() {
	words := strings.Fields(strings.ToLower(m.filter.Value()))
	m.matches = nil
	for _, model := range m.models {
		lower := strings.ToLower(model)
		if !slices.ContainsFunc(words, func(word string) bool { return !strings.Contains(lower, word) }) {
			m.matches = append(m.matches, model)
		}
	}
	m.match = 0
}

func (m *menuModel) pickerKey(msg tea.KeyMsg) (tea.Model, tea.Cmd) {
	switch msg.String() {
	case "ctrl+c":
		return m, tea.Quit
	case "esc":
		m.picking = false
		m.filter.Blur()
		return m, nil
	case "up", "ctrl+p":
		m.match = max(m.match-1, 0)
	case "down", "ctrl+n":
		m.match = min(m.match+1, max(len(m.matches)-1, 0))
	case "enter":
		if len(m.matches) > 0 {
			model := m.matches[m.match]
			return m.pick(menuItem{label: model, action: "review", model: model})
		}
	case "ctrl+s":
		if len(m.matches) > 0 {
			m.starErr = m.toggleFavorite(m.matches[m.match])
		}
	default:
		var cmd tea.Cmd
		m.filter, cmd = m.filter.Update(msg)
		m.matchModels()
		return m, cmd
	}
	return m, nil
}

func (m *menuModel) instructionsKey(msg tea.KeyMsg) (tea.Model, tea.Cmd) {
	switch msg.String() {
	case "ctrl+c":
		return m, tea.Quit
	case "esc":
		m.picked = nil
		m.input.Blur()
		return m, nil
	case "enter":
		m.result = &menuResult{Action: "review", Model: m.model(m.picked.model), Instructions: strings.TrimSpace(m.input.Value())}
		return m, tea.Quit
	}
	var cmd tea.Cmd
	m.input, cmd = m.input.Update(msg)
	return m, cmd
}

func (m *menuModel) View() string {
	switch {
	case m.picked != nil:
		heading := accent.Bold(true).Render(m.picked.label)
		if detail := m.detail(*m.picked); detail != "" {
			heading += dim.Render(" · " + detail)
		}
		return menuPage.Render(strings.Join([]string{
			heading,
			bold.Render("Instructions") + dim.Render(" for this review (optional)"),
			inputBox.Render(m.input.View()),
			dim.Render("enter start review · alt+enter newline · esc back"),
		}, "\n"))
	case m.picking:
		return menuPage.Render(m.pickerView())
	}
	labelWidth := 0
	for _, item := range m.items {
		if item.model != "" {
			labelWidth = max(labelWidth, lipgloss.Width(item.label))
		}
	}
	var rows []string
	if m.chat {
		rows = append(rows, bold.Render("Chat with PR"), dim.Render("Choose a model · diff only, no checkout"), "")
	}
	for i, item := range m.items {
		if i > 0 && m.items[i-1].action == "other" {
			rows = append(rows, "")
		}
		row := choiceRow(i, i == m.cursor, item.label)
		if detail := m.detail(item); detail != "" {
			row += strings.Repeat(" ", labelWidth-lipgloss.Width(item.label)+2) + dim.Render(detail)
		}
		rows = append(rows, row)
	}
	rows = append(rows, "", dim.Render("f fast mode: "+map[bool]string{false: "off", true: "on"}[m.fast]))
	rows = append(rows, dim.Render(fmt.Sprintf("1–%d choose · ↑/↓ move · enter select · esc/q cancel", len(m.items))))
	return menuPage.Render(strings.Join(rows, "\n"))
}

func (m *menuModel) pickerView() string {
	rows := []string{bold.Render("Other model") + dim.Render(" · from opencode models"), m.filter.View()}
	switch {
	case m.modelsErr != nil:
		rows = append(rows, "Could not list OpenCode models: "+m.modelsErr.Error())
	case m.models == nil:
		rows = append(rows, dim.Render("Loading models…"))
	case len(m.matches) == 0:
		rows = append(rows, dim.Render("No model matches."))
	}
	first := min(max(m.match-pickerRows/2, 0), max(len(m.matches)-pickerRows, 0))
	for i := first; i < min(first+pickerRows, len(m.matches)); i++ {
		star := "  "
		if m.favorite(m.matches[i]) >= 0 {
			star = "★ "
		}
		pointer, style := "  ", lipgloss.NewStyle()
		if i == m.match {
			pointer, style = accent.Render("› "), accent.Bold(true)
		}
		rows = append(rows, pointer+style.Render(star+m.matches[i]))
	}
	if m.starErr != nil {
		rows = append(rows, "Could not save favorites: "+m.starErr.Error())
	}
	rows = append(rows, "", dim.Render(fmt.Sprintf("%d models · enter choose · ctrl+s star · esc back", len(m.matches))))
	return strings.Join(rows, "\n")
}

// runMenu shows the menu and writes the choice to result as JSON; a cancelled
// menu leaves result untouched.
func runMenu(result string, chat bool) error {
	m := newMenuModel(favoritesPath(), chat)
	if _, err := tea.NewProgram(m, tea.WithAltScreen()).Run(); err != nil {
		return err
	}
	if m.result == nil {
		return nil
	}
	choice, err := json.Marshal(m.result)
	if err != nil {
		return err
	}
	return os.WriteFile(result, choice, 0o600)
}
