// Package inbox decides which pull requests need you to act again, how urgent
// each one is, and whether you have already read what changed.
package inbox

import (
	"encoding/json"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"time"
)

// Kind is a reason to act on a PR. Kinds are declared most urgent first.
type Kind int

const (
	Requested Kind = iota
	RequestedReviewed
	RequestedApproved
	Reply
	Mention
	ChangesRequested
	Approved
	Commented
	BotReview
	ReadyToMerge
	ChecksFailing
	Conflict
)

var kindNames = [...]string{
	"review requested", "review requested, already reviewed", "review requested, already approved",
	"reply", "mention",
	"changes requested", "approved", "commented", "bot review",
	"ready to merge", "checks failing", "merge conflict",
}

func (k Kind) String() string { return kindNames[k] }

func (k Kind) MarshalJSON() ([]byte, error) { return json.Marshal(k.String()) }

func (k *Kind) UnmarshalJSON(data []byte) error {
	var name string
	if err := json.Unmarshal(data, &name); err != nil {
		return err
	}
	i := slices.Index(kindNames[:], name)
	if i < 0 {
		return fmt.Errorf("unknown signal %q", name)
	}
	*k = Kind(i)
	return nil
}

// Tier groups kinds: 1 review asked of you, unreviewed before reviewed before
// approved, 2 conversation with you, 3 review on your PR, colleagues' before
// bots', 4 your PR can move.
func (k Kind) Tier() int {
	switch {
	case k <= RequestedApproved:
		return 1
	case k <= Mention:
		return 2
	case k <= BotReview:
		return 3
	}
	return 4
}

// Signal is one reason to act, from Who at At. Conflicts have no time. Count
// says how many threads one person replied in, and is zero for a single one.
type Signal struct {
	Kind  Kind      `json:"kind"`
	Who   string    `json:"who,omitempty"`
	At    time.Time `json:"at,omitzero"`
	URL   string    `json:"url,omitempty"`
	Count int       `json:"count,omitempty"`
}

// MarshalJSON adds the signal's text, for screens that do not know the kinds.
func (s Signal) MarshalJSON() ([]byte, error) {
	type fields Signal
	return json.Marshal(struct {
		fields
		Text string `json:"text"`
	}{fields(s), s.Text()})
}

// Text says what happened, in a sentence.
func (s Signal) Text() string {
	switch s.Kind {
	case Requested:
		return s.Who + " asked for your review"
	case RequestedReviewed:
		return s.Who + " asked for your review; others already reviewed"
	case RequestedApproved:
		return s.Who + " asked for your review; already approved"
	case Reply:
		if s.Count > 1 {
			return fmt.Sprintf("%s replied in %d threads", s.Who, s.Count)
		}
		return s.Who + " replied in your thread"
	case Mention:
		return s.Who + " mentioned you"
	case ChangesRequested:
		return s.Who + " requested changes"
	case Approved:
		return s.Who + " approved"
	case Commented:
		return s.Who + " commented"
	case BotReview:
		return s.Who + " reviewed"
	}
	text := s.Kind.String()
	return strings.ToUpper(text[:1]) + text[1:]
}

type Actor struct {
	Login string `json:"login"`
	Type  string `json:"__typename"`
}

func (a Actor) IsBot() bool { return a.Type == "Bot" }

type Review struct {
	Author      Actor     `json:"author"`
	State       string    `json:"state"`
	SubmittedAt time.Time `json:"submittedAt"`
	URL         string    `json:"url"`
	Body        string    `json:"body"`
}

type Comment struct {
	Author    Actor     `json:"author"`
	CreatedAt time.Time `json:"createdAt"`
	URL       string    `json:"url"`
	Body      string    `json:"body"`
}

type Thread struct {
	IsResolved bool
	Comments   []Comment
}

// ReviewRequest names a user login, or "team:<slug>" for a team.
type ReviewRequest struct {
	Reviewer string
	At       time.Time
}

type Check struct {
	Failed bool
	At     time.Time
}

// PR holds what the inbox needs to know about one open pull request.
type PR struct {
	Repo            string
	Number          int
	Title           string
	URL             string
	Body            string
	Branch          string
	Author          Actor
	IsDraft         bool
	CreatedAt       time.Time
	Mergeable       string
	MergeState      string
	ReviewDecision  string
	HeadSHA         string
	HeadCommittedAt time.Time
	ChecksFailed    bool
	Checks          []Check
	Reviews         []Review
	Comments        []Comment
	Threads         []Thread
	ReviewRequests  []ReviewRequest
}

// Signals lists what asks viewer to act on pr, most urgent first. requested
// says a search found the review requested of viewer or one of their teams;
// mentioned says their notification for pr is about a mention.
func Signals(pr PR, viewer string, requested bool, mentioned bool) []Signal {
	var signals []Signal
	add := func(kind Kind, who string, at time.Time, url string) {
		signals = append(signals, Signal{Kind: kind, Who: who, At: at, URL: url})
	}
	latest := latestReviews(pr.Reviews)
	if pr.Author.Login == viewer {
		var approvedAt time.Time
		for _, r := range latest {
			if r.Author.Login == viewer {
				continue
			}
			if r.Author.IsBot() {
				add(BotReview, r.Author.Login, r.SubmittedAt, "")
				continue
			}
			kind, ok := map[string]Kind{"CHANGES_REQUESTED": ChangesRequested, "APPROVED": Approved, "COMMENTED": Commented}[r.State]
			if !ok {
				continue
			}
			add(kind, r.Author.Login, r.SubmittedAt, "")
			if kind == Approved && r.SubmittedAt.After(approvedAt) {
				approvedAt = r.SubmittedAt
			}
		}
		if !approvedAt.IsZero() && pr.MergeState == "CLEAN" && !pr.IsDraft {
			add(ReadyToMerge, "", approvedAt, "")
		}
		if pr.ChecksFailed {
			add(ChecksFailing, "", lastFailure(pr), "")
		}
		if pr.Mergeable == "CONFLICTING" {
			add(Conflict, "", time.Time{}, "")
		}
	} else if requested {
		at := requestedAt(pr, viewer)
		add(requestKind(pr, latest, viewer, at), pr.Author.Login, at, "")
	}
	replies := map[string]int{}
	for _, t := range pr.Threads {
		c, ok := reply(t, viewer)
		if !ok {
			continue
		}
		i, seen := replies[c.Author.Login]
		if !seen {
			replies[c.Author.Login] = len(signals)
			add(Reply, c.Author.Login, c.CreatedAt, c.URL)
			continue
		}
		s := &signals[i]
		s.Count = max(s.Count, 1) + 1
		if c.CreatedAt.After(s.At) {
			s.At, s.URL = c.CreatedAt, c.URL
		}
	}
	if c, ok := lastMention(pr, viewer); mentioned && ok {
		add(Mention, c.Author.Login, c.CreatedAt, c.URL)
	}
	slices.SortStableFunc(signals, func(a, b Signal) int {
		if a.Kind != b.Kind {
			return int(a.Kind - b.Kind)
		}
		return a.At.Compare(b.At)
	})
	return signals
}

// latestReviews keeps each reviewer's last submitted review.
func latestReviews(reviews []Review) []Review {
	var latest []Review
	for _, r := range reviews {
		if r.State == "PENDING" || r.State == "DISMISSED" {
			continue
		}
		if i := slices.IndexFunc(latest, func(l Review) bool { return l.Author.Login == r.Author.Login }); i >= 0 {
			latest = slices.Delete(latest, i, i+1)
		}
		latest = append(latest, r)
	}
	return latest
}

// requestKind says how much a review requested of viewer at still matters:
// less once colleagues reviewed, least once the PR has the approvals it needs.
// A re-request after viewer's own review asks for them by name, so it matters
// as much as a first request.
func requestKind(pr PR, latest []Review, viewer string, at time.Time) Kind {
	var reviewed, approved bool
	for _, r := range latest {
		if r.Author.Login == viewer && r.SubmittedAt.Before(at) {
			return Requested
		}
		if r.Author.Login != viewer && r.Author.Login != pr.Author.Login && !r.Author.IsBot() {
			reviewed = true
			approved = approved || r.State == "APPROVED"
		}
	}
	switch {
	case pr.ReviewDecision == "APPROVED" || approved && pr.ReviewDecision == "":
		return RequestedApproved
	case reviewed:
		return RequestedReviewed
	}
	return Requested
}

func requestedAt(pr PR, viewer string) time.Time {
	at := pr.CreatedAt
	for _, r := range pr.ReviewRequests {
		if (r.Reviewer == viewer || strings.HasPrefix(r.Reviewer, "team:")) && r.At.After(at) {
			at = r.At
		}
	}
	return at
}

func lastFailure(pr PR) time.Time {
	at := pr.HeadCommittedAt
	for _, c := range pr.Checks {
		if c.Failed && c.At.After(at) {
			at = c.At
		}
	}
	return at
}

// lastMention is the latest text a colleague wrote on pr that mentions viewer.
// A mention notification is no help here: GitHub keeps its reason at mention
// while moving its time with every later push or comment.
func lastMention(pr PR, viewer string) (Comment, bool) {
	written := append([]Comment{{Author: pr.Author, CreatedAt: pr.CreatedAt, URL: pr.URL, Body: pr.Body}}, pr.Comments...)
	for _, r := range pr.Reviews {
		written = append(written, Comment{Author: r.Author, CreatedAt: r.SubmittedAt, URL: r.URL, Body: r.Body})
	}
	for _, t := range pr.Threads {
		written = append(written, t.Comments...)
	}
	var last Comment
	for _, c := range written {
		if c.Author.Login != viewer && mentions(c.Body, viewer) && c.CreatedAt.After(last.CreatedAt) {
			last = c
		}
	}
	return last, !last.CreatedAt.IsZero()
}

// mentions says body @-mentions login, which GitHub matches ignoring case.
func mentions(body, login string) bool {
	return regexp.MustCompile(`(?i)(^|[^\w@-])@` + regexp.QuoteMeta(login) + `($|[^\w-])`).MatchString(body)
}

// reply is the last comment of an open thread viewer took part in, when a
// colleague wrote it.
func reply(t Thread, viewer string) (Comment, bool) {
	if t.IsResolved || len(t.Comments) == 0 {
		return Comment{}, false
	}
	last := t.Comments[len(t.Comments)-1]
	joined := slices.ContainsFunc(t.Comments, func(c Comment) bool { return c.Author.Login == viewer })
	return last, joined && last.Author.Login != viewer && !last.Author.IsBot()
}
