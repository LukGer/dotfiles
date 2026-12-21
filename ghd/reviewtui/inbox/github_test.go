package inbox

import (
	"fmt"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"
)

const prNode = `{
  "number": 7, "title": "Add a thing", "url": "https://github.com/o/r/pull/7", "body": "Why.",
  "headRefName": "feat/thing", "isDraft": false, "createdAt": "2026-12-01T00:00:00Z",
  "repository": {"nameWithOwner": "o/r"}, "author": {"login": "ada", "__typename": "User"},
  "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "reviewDecision": "REVIEW_REQUIRED",
  "reviews": {"nodes": [{"author": {"login": "coderabbitai", "__typename": "Bot"}, "state": "COMMENTED", "submittedAt": "2026-12-01T02:00:00Z", "url": "r", "body": "Looks off."}]},
  "comments": {"nodes": [{"author": {"login": "bob", "__typename": "User"}, "createdAt": "2026-12-01T02:30:00Z", "url": "c", "body": "@me ?"}]},
  "reviewThreads": {"nodes": [{"isResolved": false, "comments": {"nodes": [{"author": null, "createdAt": "2026-12-01T03:00:00Z", "url": "u", "body": "Why?"}]}}]},
  "timelineItems": {"nodes": [
    {"createdAt": "2026-12-01T01:00:00Z", "requestedReviewer": {"__typename": "User", "login": "me"}},
    {"createdAt": "2026-12-01T01:30:00Z", "requestedReviewer": {"__typename": "Team", "slug": "web"}}
  ]},
  "commits": {"nodes": [{"commit": {"oid": "abc", "committedDate": "2026-12-01T04:00:00Z", "statusCheckRollup": {"state": "FAILURE", "contexts": {"nodes": [
    {"__typename": "CheckRun", "conclusion": "FAILURE", "completedAt": "2026-12-01T05:00:00Z"},
    {"__typename": "CheckRun", "conclusion": "CANCELLED", "completedAt": "2026-12-01T06:00:00Z"},
    {"__typename": "CheckRun", "conclusion": null, "completedAt": null},
    {"__typename": "StatusContext", "state": "ERROR", "createdAt": "2026-12-01T07:00:00Z"}
  ]}}}}]}
}`

func hour(h int, m int) time.Time { return time.Date(2026, 12, 1, h, m, 0, 0, time.UTC) }

func TestDecodePR(t *testing.T) {
	page := `{"data": {"viewer": {"login": "me"}, "search": {"pageInfo": {"hasNextPage": false, "endCursor": "x"}, "nodes": [` + prNode + `, {}]}}}`
	got, err := decodeSearch([]byte(page))
	if err != nil {
		t.Fatal(err)
	}
	want := PR{
		Repo: "o/r", Number: 7, Title: "Add a thing", URL: "https://github.com/o/r/pull/7", Body: "Why.", Branch: "feat/thing",
		Author: ada, CreatedAt: hour(0, 0), Mergeable: "MERGEABLE", MergeState: "BLOCKED", ReviewDecision: "REVIEW_REQUIRED",
		HeadSHA: "abc", HeadCommittedAt: hour(4, 0), ChecksFailed: true,
		Checks:         []Check{{Failed: true, At: hour(5, 0)}, {At: hour(6, 0)}, {}, {Failed: true, At: hour(7, 0)}},
		Reviews:        []Review{{Author: rabbit, State: "COMMENTED", SubmittedAt: hour(2, 0), URL: "r", Body: "Looks off."}},
		Comments:       []Comment{{Author: bob, CreatedAt: hour(2, 30), URL: "c", Body: "@me ?"}},
		Threads:        []Thread{thread(false, Comment{CreatedAt: hour(3, 0), URL: "u", Body: "Why?"})},
		ReviewRequests: []ReviewRequest{{Reviewer: "me", At: hour(1, 0)}, {Reviewer: "team:web", At: hour(1, 30)}},
	}
	if got.viewer != "me" || !got.done || len(got.prs) != 1 || !reflect.DeepEqual(got.prs[0], want) {
		t.Fatalf("got %+v\nwant %+v", got, want)
	}
}

func TestDecodeNotifications(t *testing.T) {
	body := `[
	  {"id": "11", "reason": "mention", "updated_at": "2026-12-01T02:00:00Z", "last_read_at": null,
	   "subject": {"type": "PullRequest", "url": "https://api.github.com/repos/o/r/pulls/7"}, "repository": {"full_name": "o/r"}},
	  {"id": "12", "reason": "subscribed", "updated_at": "2026-12-01T02:00:00Z", "last_read_at": "2026-12-01T01:00:00Z",
	   "subject": {"type": "Issue", "url": "https://api.github.com/repos/o/r/issues/8"}, "repository": {"full_name": "o/r"}}
	][
	  {"id": "13", "reason": "author", "updated_at": "2026-12-01T03:00:00Z", "last_read_at": "2026-12-01T01:00:00Z",
	   "subject": {"type": "PullRequest", "url": "https://api.github.com/repos/o/s/pulls/9"}, "repository": {"full_name": "o/s"}}
	]`
	got, err := decodeNotifications([]byte(body))
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]Notification{
		"o/r#7": {ThreadID: "11", Reason: "mention"},
		"o/s#9": {ThreadID: "13", Reason: "author", LastReadAt: hour(1, 0)},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %+v", got)
	}
}

func TestFetchPagesBothSearchesAndMarksRequested(t *testing.T) {
	node := func(n int) string {
		return strings.Replace(strings.Replace(prNode, `"number": 7`, fmt.Sprintf(`"number": %d`, n), 1), `"pull/7"`, fmt.Sprintf(`"pull/%d"`, n), 1)
	}
	page := func(next bool, numbers ...int) string {
		var nodes []string
		for _, n := range numbers {
			nodes = append(nodes, node(n))
		}
		return fmt.Sprintf(`{"data": {"viewer": {"login": "me"}, "search": {"pageInfo": {"hasNextPage": %v, "endCursor": "c%d"}, "nodes": [%s]}}}`,
			next, numbers[len(numbers)-1], strings.Join(nodes, ","))
	}
	var calls []string
	var mu sync.Mutex
	gh := func(args ...string) ([]byte, error) {
		call := strings.Join(args, " ")
		mu.Lock()
		calls = append(calls, call)
		mu.Unlock()
		switch {
		case strings.Contains(call, "notifications"):
			return []byte(`[]`), nil
		case strings.Contains(call, "review-requested:@me") && strings.Contains(call, "after=c2"):
			return []byte(page(false, 3)), nil
		case strings.Contains(call, "review-requested:@me"):
			return []byte(page(true, 1, 2)), nil
		case strings.Contains(call, "involves:@me"):
			return []byte(page(false, 2, 4)), nil
		}
		return nil, fmt.Errorf("unexpected %s", call)
	}
	got, err := Fetch(gh)
	if err != nil {
		t.Fatal(err)
	}
	var numbers []int
	for _, pr := range got.PRs {
		numbers = append(numbers, pr.Number)
	}
	slices.Sort(numbers)
	if !slices.Equal(numbers, []int{1, 2, 3, 4}) || got.Viewer != "me" {
		t.Fatalf("prs %v viewer %q, calls %v", numbers, got.Viewer, calls)
	}
	if want := map[string]bool{"o/r#1": true, "o/r#2": true, "o/r#3": true}; !reflect.DeepEqual(got.Requested, want) {
		t.Fatalf("requested %v", got.Requested)
	}
}

func TestNotificationsTag(t *testing.T) {
	const fresh = "HTTP/2.0 200 OK\r\nEtag: W/\"new\"\r\nX-Poll-Interval: 60\r\n\r\n[]"
	for _, tc := range []struct {
		name, known, out string
		err              error
		wantArgs, want   string
		wantErr          bool
	}{
		{"first ask", "", fresh, nil, "api -i notifications?all=true&per_page=1", `W/"new"`, false},
		{"changed", `W/"old"`, fresh, nil, `api -i -H If-None-Match: W/"old" notifications?all=true&per_page=1`, `W/"new"`, false},
		{"unchanged", `W/"old"`, "", fmt.Errorf("gh api: gh: HTTP 304"), `api -i -H If-None-Match: W/"old" notifications?all=true&per_page=1`, `W/"old"`, false},
		{"offline", `W/"old"`, "", fmt.Errorf("gh api: offline"), `api -i -H If-None-Match: W/"old" notifications?all=true&per_page=1`, "", true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var args string
			got, err := NotificationsTag(func(a ...string) ([]byte, error) {
				args = strings.Join(a, " ")
				return []byte(tc.out), tc.err
			}, tc.known)
			if args != tc.wantArgs || got != tc.want || (err != nil) != tc.wantErr {
				t.Fatalf("asked %q, got %q, %v", args, got, err)
			}
		})
	}
}
