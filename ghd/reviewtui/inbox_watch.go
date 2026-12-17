package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"slices"
	"strings"
	"time"

	"ghd/reviewtui/inbox"
)

// inboxUpdate is one line of ghd inbox --watch.
type inboxUpdate struct {
	Rows   []inbox.Row  `json:"rows"`
	Alerts []inboxAlert `json:"alerts,omitempty"`
	Error  string       `json:"error,omitempty"`
}

// inboxAlert is a PR that newly needs you, and why.
type inboxAlert struct {
	Key  string `json:"key"`
	Text string `json:"text"`
}

// inboxWatch keeps another screen's inbox up to date with the rules of the
// terminal one.
type inboxWatch struct {
	load      func() ([]inbox.Row, error)
	gh        inbox.Gh
	marksPath string
	cachePath string
	now       func() time.Time
	out       io.Writer
	rows      []inbox.Row
	tag       string
	updated   time.Time
}

func watchInbox() error {
	w := &inboxWatch{
		load: func() ([]inbox.Row, error) { return loadInbox(inbox.RunGh, inbox.MarksPath()) }, gh: inbox.RunGh,
		marksPath: inbox.MarksPath(), cachePath: inboxCachePath(), now: time.Now, out: os.Stdout,
	}
	return w.run(os.Stdin, time.Tick(inboxPoll))
}

// run writes the rows whenever they change, until commands ends. It takes
// "reload", "read <key>...", "unread <key>...", "hide <key>...", and "unhide <key>...", one per line.
func (w *inboxWatch) run(commands io.Reader, ticks <-chan time.Time) error {
	lines := make(chan string)
	go func() {
		defer close(lines)
		for scanner := bufio.NewScanner(commands); scanner.Scan(); {
			lines <- scanner.Text()
		}
	}()
	if err := w.reload(); err != nil {
		return err
	}
	for {
		var err error
		select {
		case line, ok := <-lines:
			if !ok {
				return nil
			}
			err = w.command(strings.Fields(line))
		case <-ticks:
			if w.due() {
				err = w.reload()
			}
		}
		if err != nil {
			return err
		}
	}
}

// due reports whether your notifications changed, or CI and merge state may have.
func (w *inboxWatch) due() bool {
	if w.now().Sub(w.updated) >= inboxSweep {
		return true
	}
	tag, err := inbox.NotificationsTag(w.gh, w.tag)
	changed := err != nil || tag != w.tag
	w.tag = tag
	return changed
}

func (w *inboxWatch) reload() error {
	rows, err := w.load()
	if err != nil {
		return w.write(nil, err)
	}
	var alerts []inboxAlert
	if !w.updated.IsZero() {
		alerts = alertsOf(w.rows, rows)
	}
	w.rows, w.updated = rows, w.now()
	saveInbox(w.cachePath, rows)
	return w.write(alerts, nil)
}

func alertsOf(before, next []inbox.Row) []inboxAlert {
	var alerts []inboxAlert
	for _, row := range next {
		for _, signal := range inbox.Alerts(before, []inbox.Row{row}) {
			alerts = append(alerts, inboxAlert{inbox.Key(row.PR.Repo, row.PR.Number), signal.Text()})
		}
	}
	return alerts
}

func (w *inboxWatch) command(words []string) error {
	if len(words) == 0 {
		return nil
	}
	if words[0] == "reload" {
		return w.reload()
	}
	var marked []inbox.Row
	var errs []error
	for i := range w.rows {
		row := &w.rows[i]
		if !slices.Contains(words[1:], inbox.Key(row.PR.Repo, row.PR.Number)) {
			continue
		}
		switch words[0] {
		case "read":
			errs = append(errs, inbox.MarkRead(w.marksPath, row, w.now()))
			marked = append(marked, *row)
		case "unread":
			errs = append(errs, inbox.MarkUnread(w.marksPath, row, w.now()))
		case "hide":
			wasUnread := row.Unread
			errs = append(errs, inbox.MarkHidden(w.marksPath, row, w.now()))
			if wasUnread {
				marked = append(marked, *row)
			}
		case "unhide":
			errs = append(errs, inbox.MarkUnhidden(w.marksPath, row))
		default:
			return w.write(nil, fmt.Errorf("unknown inbox command %q", words[0]))
		}
	}
	saveInbox(w.cachePath, w.rows)
	if err := w.write(nil, errors.Join(errs...)); err != nil {
		return err
	}
	for _, row := range marked {
		if err := inbox.ReadOnGitHub(w.gh, row); err != nil {
			return w.write(nil, err)
		}
	}
	return nil
}

func (w *inboxWatch) write(alerts []inboxAlert, problem error) error {
	update := inboxUpdate{Rows: w.rows, Alerts: alerts}
	if problem != nil {
		update.Error = problem.Error()
	}
	return json.NewEncoder(w.out).Encode(update)
}
