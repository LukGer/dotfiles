package inbox

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os/exec"
	"strings"
	"sync"
	"time"
)

// Gh runs the gh CLI with args and returns its standard output.
type Gh func(args ...string) ([]byte, error)

// RunGh is the real gh.
func RunGh(args ...string) ([]byte, error) {
	out, err := exec.Command("gh", args...).Output()
	if exit := (*exec.ExitError)(nil); errors.As(err, &exit) {
		return nil, fmt.Errorf("gh %s: %s", args[0], bytes.TrimSpace(exit.Stderr))
	}
	return out, err
}

// Snapshot is everything the inbox reads from GitHub in one refresh.
type Snapshot struct {
	Viewer    string
	PRs       []PR
	Requested map[string]bool
	Threads   map[string]Notification
}

const (
	requestedSearch = "is:pr is:open archived:false review-requested:@me"
	involvedSearch  = "is:pr is:open archived:false involves:@me"
	// notificationWindow bounds how far back read state is looked up; older
	// PRs fall back to what ghd remembers locally.
	notificationWindow = 60 * 24 * time.Hour
)

// Fetch reads the open PRs that involve you or ask for your review, and your
// recent notification threads, all at once.
func Fetch(gh Gh) (Snapshot, error) {
	var requested, involved searchPage
	var threads map[string]Notification
	errs := make([]error, 3)
	var wg sync.WaitGroup
	wg.Go(func() { requested, errs[0] = searchAll(gh, requestedSearch) })
	wg.Go(func() { involved, errs[1] = searchAll(gh, involvedSearch) })
	wg.Go(func() {
		since := time.Now().Add(-notificationWindow).UTC().Format(time.RFC3339)
		var out []byte
		if out, errs[2] = gh("api", "--paginate", "notifications?all=true&per_page=50&since="+since); errs[2] == nil {
			threads, errs[2] = decodeNotifications(out)
		}
	})
	wg.Wait()
	if err := errors.Join(errs...); err != nil {
		return Snapshot{}, err
	}
	snap := Snapshot{Viewer: requested.viewer, Requested: map[string]bool{}, Threads: threads}
	seen := map[string]bool{}
	for _, pr := range append(requested.prs, involved.prs...) {
		key := Key(pr.Repo, pr.Number)
		if !seen[key] {
			seen[key] = true
			snap.PRs = append(snap.PRs, pr)
		}
	}
	for _, pr := range requested.prs {
		snap.Requested[Key(pr.Repo, pr.Number)] = true
	}
	return snap, nil
}

// NotificationsTag returns the ETag of your notifications, which changes
// whenever any of them does. Asking with the known tag costs no rate limit
// while nothing changed; GitHub ignores If-Modified-Since here.
func NotificationsTag(gh Gh, known string) (string, error) {
	args := []string{"api", "-i"}
	if known != "" {
		args = append(args, "-H", "If-None-Match: "+known)
	}
	out, err := gh(append(args, "notifications?all=true&per_page=1")...)
	if err != nil && strings.HasSuffix(err.Error(), "HTTP 304") {
		return known, nil
	} else if err != nil {
		return "", err
	}
	for line := range strings.Lines(string(out)) {
		if name, value, ok := strings.Cut(line, ":"); ok && strings.EqualFold(name, "etag") {
			return strings.TrimSpace(value), nil
		}
	}
	return "", errors.New("notifications came back without an ETag")
}

// searchAll follows a PR search through all its pages.
func searchAll(gh Gh, search string) (searchPage, error) {
	var all searchPage
	for {
		args := []string{"api", "graphql", "-f", "query=" + prQuery, "-f", "q=" + search}
		if all.cursor != "" {
			args = append(args, "-f", "after="+all.cursor)
		}
		out, err := gh(args...)
		if err != nil {
			return searchPage{}, err
		}
		page, err := decodeSearch(out)
		if err != nil {
			return searchPage{}, err
		}
		all.viewer, all.cursor = page.viewer, page.cursor
		all.prs = append(all.prs, page.prs...)
		if page.done {
			return all, nil
		}
	}
}

const prQuery = `query($q: String!, $after: String) {
  viewer { login }
  search(query: $q, type: ISSUE, first: 25, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on PullRequest {
      number title url body headRefName isDraft createdAt
      repository { nameWithOwner }
      author { login __typename }
      mergeable mergeStateStatus reviewDecision
      reviews(last: 30) { nodes { author { login __typename } state submittedAt url body } }
      comments(last: 30) { nodes { author { login __typename } createdAt url body } }
      reviewThreads(last: 30) { nodes { isResolved comments(last: 5) { nodes { author { login __typename } createdAt url body } } } }
      timelineItems(last: 5, itemTypes: [REVIEW_REQUESTED_EVENT]) { nodes { ... on ReviewRequestedEvent {
        createdAt requestedReviewer { __typename ... on User { login } ... on Team { slug } }
      } } }
      commits(last: 1) { nodes { commit { oid committedDate statusCheckRollup { state contexts(first: 40) { nodes {
        __typename
        ... on CheckRun { conclusion completedAt }
        ... on StatusContext { state createdAt }
      } } } } } }
    } }
  }
}`

type searchPage struct {
	viewer string
	prs    []PR
	cursor string
	done   bool
}

type nodes[T any] struct {
	Nodes []T `json:"nodes"`
}

type prNodeJSON struct {
	Number      int       `json:"number"`
	Title       string    `json:"title"`
	URL         string    `json:"url"`
	Body        string    `json:"body"`
	HeadRefName string    `json:"headRefName"`
	IsDraft     bool      `json:"isDraft"`
	CreatedAt   time.Time `json:"createdAt"`
	Repository  struct {
		NameWithOwner string `json:"nameWithOwner"`
	} `json:"repository"`
	Author         *Actor             `json:"author"`
	Mergeable      string             `json:"mergeable"`
	MergeState     string             `json:"mergeStateStatus"`
	ReviewDecision string             `json:"reviewDecision"`
	Reviews        nodes[reviewJSON]  `json:"reviews"`
	Comments       nodes[commentJSON] `json:"comments"`
	ReviewThreads  nodes[struct {
		IsResolved bool               `json:"isResolved"`
		Comments   nodes[commentJSON] `json:"comments"`
	}] `json:"reviewThreads"`
	TimelineItems nodes[struct {
		CreatedAt         time.Time `json:"createdAt"`
		RequestedReviewer *struct {
			Type  string `json:"__typename"`
			Login string `json:"login"`
			Slug  string `json:"slug"`
		} `json:"requestedReviewer"`
	}] `json:"timelineItems"`
	Commits nodes[struct {
		Commit struct {
			Oid               string    `json:"oid"`
			CommittedDate     time.Time `json:"committedDate"`
			StatusCheckRollup *struct {
				State    string `json:"state"`
				Contexts nodes[struct {
					Type        string     `json:"__typename"`
					Conclusion  string     `json:"conclusion"`
					CompletedAt *time.Time `json:"completedAt"`
					State       string     `json:"state"`
					CreatedAt   *time.Time `json:"createdAt"`
				}] `json:"contexts"`
			} `json:"statusCheckRollup"`
		} `json:"commit"`
	}] `json:"commits"`
}

// Authors of deleted accounts come back as null.
type reviewJSON struct {
	Author      *Actor    `json:"author"`
	State       string    `json:"state"`
	SubmittedAt time.Time `json:"submittedAt"`
	URL         string    `json:"url"`
	Body        string    `json:"body"`
}

type commentJSON struct {
	Author    *Actor    `json:"author"`
	CreatedAt time.Time `json:"createdAt"`
	URL       string    `json:"url"`
	Body      string    `json:"body"`
}

func (c commentJSON) comment() Comment {
	return Comment{Author: actor(c.Author), CreatedAt: c.CreatedAt, URL: c.URL, Body: c.Body}
}

func actor(a *Actor) Actor {
	if a == nil {
		return Actor{}
	}
	return *a
}

func decodeSearch(data []byte) (searchPage, error) {
	var body struct {
		Data struct {
			Viewer struct {
				Login string `json:"login"`
			} `json:"viewer"`
			Search struct {
				PageInfo struct {
					HasNextPage bool   `json:"hasNextPage"`
					EndCursor   string `json:"endCursor"`
				} `json:"pageInfo"`
				Nodes []prNodeJSON `json:"nodes"`
			} `json:"search"`
		} `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	if err := json.Unmarshal(data, &body); err != nil {
		return searchPage{}, fmt.Errorf("reading the PR search: %w", err)
	}
	if len(body.Errors) > 0 {
		return searchPage{}, fmt.Errorf("PR search: %s", body.Errors[0].Message)
	}
	search := body.Data.Search
	page := searchPage{viewer: body.Data.Viewer.Login, cursor: search.PageInfo.EndCursor, done: !search.PageInfo.HasNextPage}
	for _, n := range search.Nodes {
		if n.Number != 0 {
			page.prs = append(page.prs, n.pr())
		}
	}
	return page, nil
}

var failedConclusions = map[string]bool{"FAILURE": true, "TIMED_OUT": true, "STARTUP_FAILURE": true, "ACTION_REQUIRED": true, "ERROR": true}

func (n prNodeJSON) pr() PR {
	pr := PR{
		Repo: n.Repository.NameWithOwner, Number: n.Number, Title: n.Title, URL: n.URL, Body: n.Body, Branch: n.HeadRefName,
		Author: actor(n.Author), IsDraft: n.IsDraft, CreatedAt: n.CreatedAt, Mergeable: n.Mergeable, MergeState: n.MergeState,
		ReviewDecision: n.ReviewDecision,
	}
	for _, r := range n.Reviews.Nodes {
		pr.Reviews = append(pr.Reviews, Review{Author: actor(r.Author), State: r.State, SubmittedAt: r.SubmittedAt, URL: r.URL, Body: r.Body})
	}
	for _, c := range n.Comments.Nodes {
		pr.Comments = append(pr.Comments, c.comment())
	}
	for _, t := range n.ReviewThreads.Nodes {
		thread := Thread{IsResolved: t.IsResolved}
		for _, c := range t.Comments.Nodes {
			thread.Comments = append(thread.Comments, c.comment())
		}
		pr.Threads = append(pr.Threads, thread)
	}
	for _, e := range n.TimelineItems.Nodes {
		switch r := e.RequestedReviewer; {
		case r == nil:
		case r.Type == "Team":
			pr.ReviewRequests = append(pr.ReviewRequests, ReviewRequest{Reviewer: "team:" + r.Slug, At: e.CreatedAt})
		default:
			pr.ReviewRequests = append(pr.ReviewRequests, ReviewRequest{Reviewer: r.Login, At: e.CreatedAt})
		}
	}
	if len(n.Commits.Nodes) == 0 {
		return pr
	}
	head := n.Commits.Nodes[0].Commit
	pr.HeadSHA = head.Oid
	pr.HeadCommittedAt = head.CommittedDate
	if rollup := head.StatusCheckRollup; rollup != nil {
		pr.ChecksFailed = rollup.State == "FAILURE" || rollup.State == "ERROR"
		for _, c := range rollup.Contexts.Nodes {
			check := Check{Failed: failedConclusions[c.Conclusion] || failedConclusions[c.State]}
			if at := c.CompletedAt; at != nil {
				check.At = *at
			} else if at := c.CreatedAt; at != nil {
				check.At = *at
			}
			pr.Checks = append(pr.Checks, check)
		}
	}
	return pr
}

// decodeNotifications reads `gh api --paginate notifications`, one JSON array
// per page, into the threads of pull requests keyed by Key.
func decodeNotifications(data []byte) (map[string]Notification, error) {
	threads := map[string]Notification{}
	decoder := json.NewDecoder(bytes.NewReader(data))
	for {
		var page []struct {
			ID         string     `json:"id"`
			Reason     string     `json:"reason"`
			LastReadAt *time.Time `json:"last_read_at"`
			Subject    struct {
				Type string `json:"type"`
				URL  string `json:"url"`
			} `json:"subject"`
			Repository struct {
				FullName string `json:"full_name"`
			} `json:"repository"`
		}
		if err := decoder.Decode(&page); err == io.EOF {
			return threads, nil
		} else if err != nil {
			return nil, fmt.Errorf("reading notifications: %w", err)
		}
		for _, n := range page {
			at := strings.LastIndex(n.Subject.URL, "/pulls/")
			var number int
			if n.Subject.Type != "PullRequest" || at < 0 {
				continue
			}
			if _, err := fmt.Sscan(n.Subject.URL[at+len("/pulls/"):], &number); err != nil {
				continue
			}
			thread := Notification{ThreadID: n.ID, Reason: n.Reason}
			if n.LastReadAt != nil {
				thread.LastReadAt = *n.LastReadAt
			}
			threads[Key(n.Repository.FullName, number)] = thread
		}
	}
}
