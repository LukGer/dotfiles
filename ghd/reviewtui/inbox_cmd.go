package main

import (
	"encoding/json"
	"os"

	"ghd/reviewtui/inbox"
)

// loadInbox reads GitHub and the local marks into inbox rows.
func loadInbox(gh inbox.Gh, marksPath string) ([]inbox.Row, error) {
	snap, err := inbox.Fetch(gh)
	if err != nil {
		return nil, err
	}
	marks, err := inbox.LoadMarks(marksPath)
	if err != nil {
		return nil, err
	}
	return inbox.Build(snap.PRs, snap.Requested, snap.Threads, marks, snap.Viewer), nil
}

func printInbox() error {
	rows, err := loadInbox(inbox.RunGh, inbox.MarksPath())
	if err != nil {
		return err
	}
	out := json.NewEncoder(os.Stdout)
	out.SetIndent("", "  ")
	return out.Encode(rows)
}
