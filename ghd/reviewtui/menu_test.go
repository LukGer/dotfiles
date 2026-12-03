package main

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

func press(m *menuModel, keys ...tea.KeyMsg) (quit bool) {
	for _, key := range keys {
		_, cmd := m.Update(key)
		if cmd != nil {
			if _, ok := cmd().(tea.QuitMsg); ok {
				return true
			}
		}
	}
	return false
}

func runes(text string) tea.KeyMsg { return tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune(text)} }

var (
	enter    = tea.KeyMsg{Type: tea.KeyEnter}
	esc      = tea.KeyMsg{Type: tea.KeyEsc}
	down     = tea.KeyMsg{Type: tea.KeyDown}
	newline  = tea.KeyMsg{Type: tea.KeyEnter, Alt: true}
	cancelCC = tea.KeyMsg{Type: tea.KeyCtrlC}
)

var testModels = []string{"openai/gpt-6.2-sol", "openai/gpt-6.2-sol-fast", "claude-agent/opus", "claude-agent/sonnet", "vercel/alibaba/qwen3.8-max"}

var ctrlS = tea.KeyMsg{Type: tea.KeyCtrlS}

// testMenu is a menu whose favorites live in a temporary file, written first
// when favorites is not nil, and whose OpenCode models have loaded.
func testMenu(t *testing.T, favorites *string, chat bool) (*menuModel, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "ghd", "favorite-models")
	if favorites != nil {
		os.MkdirAll(filepath.Dir(path), 0o755)
		os.WriteFile(path, []byte(*favorites), 0o600)
	}
	m := newMenuModel(path, chat)
	m.Update(tea.WindowSizeMsg{Width: 70, Height: 14})
	m.Update(modelsMsg{models: testModels})
	return m, path
}

func TestMenuChoices(t *testing.T) {
	for _, tc := range []struct {
		name string
		keys []tea.KeyMsg
		want *menuResult
	}{
		{"number picks a model, enter starts without instructions", []tea.KeyMsg{runes("1"), enter},
			&menuResult{Action: "review", Model: "openai/gpt-6.2-sol#high"}},
		{"arrows and enter pick a model", []tea.KeyMsg{down, enter, enter},
			&menuResult{Action: "review", Model: "claude-agent/opus#high"}},
		{"typed instructions travel with the model, q included", []tea.KeyMsg{runes("2"), runes("quality only"), newline, runes("skip gen/"), enter},
			&menuResult{Action: "review", Model: "claude-agent/opus#high", Instructions: "quality only\nskip gen/"}},
		{"surrounding blank space is dropped", []tea.KeyMsg{runes("1"), runes("  "), newline, runes("a.go only "), enter},
			&menuResult{Action: "review", Model: "openai/gpt-6.2-sol#high", Instructions: "a.go only"}},
		{"esc returns to the list and keeps the draft", []tea.KeyMsg{runes("1"), runes("x"), esc, runes("2"), enter},
			&menuResult{Action: "review", Model: "claude-agent/opus#high", Instructions: "x"}},
		{"f switches to the model's fast sibling", []tea.KeyMsg{runes("f"), runes("1"), enter},
			&menuResult{Action: "review", Model: "openai/gpt-6.2-sol-fast#high"}},
		{"f again switches fast mode off", []tea.KeyMsg{runes("f"), runes("f"), runes("1"), enter},
			&menuResult{Action: "review", Model: "openai/gpt-6.2-sol#high"}},
		{"fast mode leaves a model without a fast sibling as it is", []tea.KeyMsg{runes("f"), runes("2"), enter},
			&menuResult{Action: "review", Model: "claude-agent/opus#high"}},
		{"other model filters every OpenCode model", []tea.KeyMsg{runes("3"), runes("qwen"), enter, enter},
			&menuResult{Action: "review", Model: "vercel/alibaba/qwen3.8-max"}},
		{"other model moves through the matches", []tea.KeyMsg{runes("3"), runes("claude"), down, enter, enter},
			&menuResult{Action: "review", Model: "claude-agent/sonnet"}},
		{"esc leaves other model for the list", []tea.KeyMsg{runes("3"), esc, runes("1"), enter},
			&menuResult{Action: "review", Model: "openai/gpt-6.2-sol#high"}},
		{"past reviews need no instructions", []tea.KeyMsg{runes("4")}, &menuResult{Action: "past"}},
		{"posting needs no instructions", []tea.KeyMsg{down, down, down, down, enter}, &menuResult{Action: "post"}},
		{"q cancels the list", []tea.KeyMsg{runes("q")}, nil},
		{"esc cancels the list", []tea.KeyMsg{esc}, nil},
		{"ctrl+c cancels while writing instructions", []tea.KeyMsg{runes("1"), runes("x"), cancelCC}, nil},
		{"ctrl+c cancels other model", []tea.KeyMsg{runes("3"), cancelCC}, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, _ := testMenu(t, nil, false)
			if !press(m, tc.keys...) {
				t.Fatalf("menu did not quit; view:\n%s", m.View())
			}
			if (tc.want == nil) != (m.result == nil) || tc.want != nil && *tc.want != *m.result {
				t.Fatalf("got %+v want %+v", m.result, tc.want)
			}
		})
	}
}

func TestMenuListsTheFavoriteModels(t *testing.T) {
	favorites := "vercel/alibaba/qwen3.8-max\n\nclaude-agent/sonnet#high\n"
	m, _ := testMenu(t, &favorites, false)
	for _, text := range []string{"1  vercel/alibaba/qwen3.8-max", "2  claude-agent/sonnet", "high", "3  Other model…"} {
		if !strings.Contains(m.View(), text) {
			t.Fatalf("list lacks %q:\n%s", text, m.View())
		}
	}
	if strings.Contains(m.View(), "gpt-6.2-sol") {
		t.Fatalf("list keeps a default favorite:\n%s", m.View())
	}
}

func TestOtherModelStarsFavorites(t *testing.T) {
	for _, tc := range []struct {
		name string
		keys []tea.KeyMsg
		want string
	}{
		{"ctrl+s stars a model", []tea.KeyMsg{runes("3"), runes("qwen"), ctrlS},
			"openai/gpt-6.2-sol#high\nclaude-agent/opus#high\nvercel/alibaba/qwen3.8-max\n"},
		{"ctrl+s unstars a favorite whatever its effort", []tea.KeyMsg{runes("3"), runes("opus"), ctrlS},
			"openai/gpt-6.2-sol#high\n"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, path := testMenu(t, nil, false)
			press(m, tc.keys...)
			if got, _ := os.ReadFile(path); string(got) != tc.want {
				t.Fatalf("favorites file is %q, want %q", got, tc.want)
			}
			press(m, esc)
			for _, line := range strings.Split(strings.TrimSpace(tc.want), "\n") {
				if !strings.Contains(m.View(), strings.SplitN(line, "#", 2)[0]) {
					t.Fatalf("list lacks favorite %q:\n%s", line, m.View())
				}
			}
		})
	}
}

func TestOtherModelShows(t *testing.T) {
	for _, tc := range []struct {
		name string
		msg  modelsMsg
		keys []tea.KeyMsg
		want []string
	}{
		{"stars on favorites", modelsMsg{models: testModels}, []tea.KeyMsg{runes("3")}, []string{"› ★ openai/gpt-6.2-sol", "  ★ claude-agent/opus", "    claude-agent/sonnet"}},
		{"no match", modelsMsg{models: testModels}, []tea.KeyMsg{runes("3"), runes("zzz")}, []string{"No model matches"}},
		{"why OpenCode listed nothing", modelsMsg{err: errors.New("port in use")}, []tea.KeyMsg{runes("3")},
			[]string{"Could not list OpenCode models: port in use"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := newMenuModel(filepath.Join(t.TempDir(), "favorite-models"), false)
			m.Update(tc.msg)
			press(m, tc.keys...)
			for _, text := range tc.want {
				if !strings.Contains(m.View(), text) {
					t.Fatalf("view lacks %q:\n%s", text, m.View())
				}
			}
		})
	}
}

func TestMenuShowsTheInstructionsStepForTheChosenModel(t *testing.T) {
	m, _ := testMenu(t, nil, false)
	for _, label := range []string{"openai/gpt-6.2-sol", "claude-agent/opus", "Other model…", "Past reviews of this PR", "Post to GitHub"} {
		if !strings.Contains(m.View(), label) {
			t.Fatalf("list lacks %q:\n%s", label, m.View())
		}
	}
	if press(m, runes("2")) {
		t.Fatal("choosing a model quit before asking for instructions")
	}
	view := m.View()
	for _, text := range []string{"claude-agent/opus", "Instructions", "enter start"} {
		if !strings.Contains(view, text) {
			t.Fatalf("instructions step lacks %q:\n%s", text, view)
		}
	}
}

func TestChatMenuPicksAModelStraightAway(t *testing.T) {
	for _, tc := range []struct {
		name string
		keys []tea.KeyMsg
		want string
	}{
		{"favorite in fast mode", []tea.KeyMsg{runes("f"), runes("1")}, "openai/gpt-6.2-sol-fast#high"},
		{"other model", []tea.KeyMsg{runes("3"), runes("qwen"), enter}, "vercel/alibaba/qwen3.8-max"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, _ := testMenu(t, nil, true)
			if !press(m, tc.keys...) {
				t.Fatal("choosing a chat model did not quit")
			}
			if want := (menuResult{Action: "chat", Model: tc.want}); *m.result != want {
				t.Fatalf("got %+v want %+v", m.result, want)
			}
		})
	}
}

func TestMenuShowsFastMode(t *testing.T) {
	for _, tc := range []struct {
		name string
		keys []tea.KeyMsg
		want []string
	}{
		{"off by default", nil, []string{"f fast mode: off"}},
		{"on after f, marked on GPT", []tea.KeyMsg{runes("f")}, []string{"f fast mode: on", "high · fast", "high · no fast mode"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, _ := testMenu(t, nil, false)
			press(m, tc.keys...)
			for _, text := range tc.want {
				if !strings.Contains(m.View(), text) {
					t.Fatalf("view lacks %q:\n%s", text, m.View())
				}
			}
		})
	}
}
