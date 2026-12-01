package inbox

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
)

// MarksPath is where ghd keeps its own read and unread marks.
func MarksPath() string {
	state := os.Getenv("XDG_STATE_HOME")
	if state == "" {
		home, _ := os.UserHomeDir()
		state = filepath.Join(home, ".local", "state")
	}
	return filepath.Join(state, "ghd", "inbox-marks.json")
}

// LoadMarks reads the marks file; a missing file has no marks.
func LoadMarks(path string) (map[string]Mark, error) {
	marks := map[string]Mark{}
	data, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return marks, nil
	}
	if err != nil {
		return nil, err
	}
	return marks, json.Unmarshal(data, &marks)
}

func SaveMarks(path string, marks map[string]Mark) error {
	data, err := json.MarshalIndent(marks, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	return os.WriteFile(path, data, 0o644)
}
