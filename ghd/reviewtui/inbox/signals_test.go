package inbox

import (
	"reflect"
	"testing"
	"time"
)

func at(hour int) time.Time { return time.Date(2026, 12, 1, hour, 0, 0, 0, time.UTC) }

var (
	me       = Actor{Login: "me", Type: "User"}
	ada      = Actor{Login: "ada", Type: "User"}
	bob      = Actor{Login: "bob", Type: "User"}
	rabbit   = Actor{Login: "coderabbitai", Type: "Bot"}
	stampBot = Actor{Login: "stamp", Type: "Bot"}
)

func review(by Actor, state string, hour int) Review {
	return Review{Author: by, State: state, SubmittedAt: at(hour)}
}

func thread(resolved bool, comments ...Comment) Thread {
	return Thread{IsResolved: resolved, Comments: comments}
}

func comment(by Actor, hour int) Comment {
	return Comment{Author: by, CreatedAt: at(hour), URL: "https://github.com/o/r/pull/1#discussion_" + by.Login}
}

func said(by Actor, hour int, body string) Comment {
	return Comment{Author: by, CreatedAt: at(hour), URL: "https://github.com/o/r/pull/1#issuecomment-" + by.Login, Body: body}
}

func failedCheck(hour int) Check { return Check{Failed: true, At: at(hour)} }

func TestSignals(t *testing.T) {
	mine := PR{Author: me, HeadCommittedAt: at(1), CreatedAt: at(0)}
	theirs := PR{Author: ada, HeadCommittedAt: at(1), CreatedAt: at(0)}
	with := func(pr PR, change func(*PR)) PR { change(&pr); return pr }

	for _, tc := range []struct {
		name      string
		pr        PR
		requested bool
		mentioned bool
		want      []Signal
	}{
		{"nothing to do on someone else's PR", theirs, false, false, nil},
		{"review requested by name", with(theirs, func(p *PR) {
			p.ReviewRequests = []ReviewRequest{{Reviewer: "me", At: at(3)}, {Reviewer: "bob", At: at(4)}}
		}), true, false, []Signal{{Kind: Requested, Who: "ada", At: at(3)}}},
		{"review requested from a team counts like a personal request", with(theirs, func(p *PR) {
			p.ReviewRequests = []ReviewRequest{{Reviewer: "team:web", At: at(5)}}
		}), true, false, []Signal{{Kind: Requested, Who: "ada", At: at(5)}}},
		{"request without a timeline event falls back to the PR's creation", theirs, true, false,
			[]Signal{{Kind: Requested, Who: "ada", At: at(0)}}},
		{"a push after my review waits for a re-request", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "CHANGES_REQUESTED", 2)}
			p.HeadCommittedAt = at(3)
		}), false, false, nil},
		{"a re-request after a push asks for my review again", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "CHANGES_REQUESTED", 2)}
			p.HeadCommittedAt = at(3)
			p.ReviewRequests = []ReviewRequest{{Reviewer: "me", At: at(4)}}
		}), true, false, []Signal{{Kind: Requested, Who: "ada", At: at(4)}}},
		{"a request colleagues reviewed without approving", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(bob, "CHANGES_REQUESTED", 2)}
		}), true, false, []Signal{{Kind: RequestedReviewed, Who: "ada", At: at(0)}}},
		{"one approval of two required is only reviewed", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(bob, "APPROVED", 2)}
			p.ReviewDecision = "REVIEW_REQUIRED"
		}), true, false, []Signal{{Kind: RequestedReviewed, Who: "ada", At: at(0)}}},
		{"a request the PR no longer needs, its approvals met", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(bob, "APPROVED", 2)}
			p.ReviewDecision = "APPROVED"
		}), true, false, []Signal{{Kind: RequestedApproved, Who: "ada", At: at(0)}}},
		{"an approval where the repo requires none", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(bob, "APPROVED", 2)}
		}), true, false, []Signal{{Kind: RequestedApproved, Who: "ada", At: at(0)}}},
		{"bot and author reviews leave a request unreviewed", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(stampBot, "APPROVED", 2), review(ada, "COMMENTED", 3)}
		}), true, false, []Signal{{Kind: Requested, Who: "ada", At: at(0)}}},
		{"a re-request after my review stays urgent though approved", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "COMMENTED", 2), review(bob, "APPROVED", 3)}
			p.ReviewDecision = "APPROVED"
			p.ReviewRequests = []ReviewRequest{{Reviewer: "me", At: at(4)}}
		}), true, false, []Signal{{Kind: Requested, Who: "ada", At: at(4)}}},
		{"reply in a thread I commented in", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(bob, 1), comment(me, 2), comment(ada, 3))}
		}), false, false, []Signal{{Kind: Reply, Who: "ada", At: at(3), URL: comment(ada, 3).URL}}},
		{"several replies from one colleague collapse into the latest", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(me, 1), comment(ada, 4)), thread(false, comment(me, 1), comment(bob, 2)), thread(false, comment(me, 1), comment(ada, 3))}
		}), false, false, []Signal{
			{Kind: Reply, Who: "bob", At: at(2), URL: comment(bob, 2).URL},
			{Kind: Reply, Who: "ada", At: at(4), URL: comment(ada, 4).URL, Count: 2},
		}},
		{"my own last word is not a reply", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(ada, 1), comment(me, 2))}
		}), false, false, nil},
		{"resolved threads and bot replies are quiet", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(true, comment(me, 1), comment(ada, 2)), thread(false, comment(me, 1), comment(rabbit, 2))}
		}), false, false, nil},
		{"threads I never joined are quiet", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(bob, 1), comment(ada, 2))}
		}), false, false, nil},
		{"mentioned, timed by the latest mention wherever it was written", with(theirs, func(p *PR) {
			p.Body = "cc @me"
			p.Comments = []Comment{said(bob, 2, "@me what do you think?"), said(ada, 7, "pushed a fix")}
			p.Threads = []Thread{thread(false, said(bob, 3, "ask @me"))}
			p.Reviews = []Review{{Author: bob, State: "COMMENTED", SubmittedAt: at(5), URL: "review", Body: "over to you, @me."}}
		}), false, true, []Signal{{Kind: Mention, Who: "bob", At: at(5), URL: "review"}}},
		{"a mention in the PR description", with(theirs, func(p *PR) {
			p.Body, p.URL = "Hi @me", "pr"
		}), false, true, []Signal{{Kind: Mention, Who: "ada", At: at(0), URL: "pr"}}},
		{"no mention found where the notification claims one", with(theirs, func(p *PR) {
			p.Comments = []Comment{said(ada, 2, "pushed")}
		}), false, true, nil},
		{"a mention without a mention notification", with(theirs, func(p *PR) {
			p.Comments = []Comment{said(ada, 2, "@me")}
		}), false, false, nil},
		{"mentioning myself", with(theirs, func(p *PR) {
			p.Comments = []Comment{said(me, 2, "note to @me")}
		}), false, true, nil},
		{"colleague reviews on my PR, latest per reviewer, mine and pending skipped", with(mine, func(p *PR) {
			p.Reviews = []Review{
				review(ada, "COMMENTED", 2), review(ada, "CHANGES_REQUESTED", 3),
				review(bob, "APPROVED", 4), review(me, "COMMENTED", 5), review(bob, "PENDING", 6),
			}
		}), false, false, []Signal{
			{Kind: ChangesRequested, Who: "ada", At: at(3)},
			{Kind: Approved, Who: "bob", At: at(4)},
		}},
		{"a colleague's plain comment review", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "COMMENTED", 2)}
		}), false, false, []Signal{{Kind: Commented, Who: "ada", At: at(2)}}},
		{"bot reviews on my PR rank below colleagues' reviews", with(mine, func(p *PR) {
			p.Reviews = []Review{review(rabbit, "COMMENTED", 2), review(stampBot, "APPROVED", 3), review(ada, "COMMENTED", 4)}
		}), false, false, []Signal{
			{Kind: Commented, Who: "ada", At: at(4)},
			{Kind: BotReview, Who: "coderabbitai", At: at(2)},
			{Kind: BotReview, Who: "stamp", At: at(3)},
		}},
		{"my approved and clean PR is ready to merge", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "APPROVED", 2), review(bob, "APPROVED", 3)}
			p.MergeState = "CLEAN"
		}), false, false, []Signal{
			{Kind: Approved, Who: "ada", At: at(2)},
			{Kind: Approved, Who: "bob", At: at(3)},
			{Kind: ReadyToMerge, At: at(3)},
		}},
		{"a bot approval alone does not make it ready", with(mine, func(p *PR) {
			p.Reviews = []Review{review(stampBot, "APPROVED", 2)}
			p.MergeState = "CLEAN"
		}), false, false, []Signal{{Kind: BotReview, Who: "stamp", At: at(2)}}},
		{"a draft is never ready to merge", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "APPROVED", 2)}
			p.MergeState = "CLEAN"
			p.IsDraft = true
		}), false, false, []Signal{{Kind: Approved, Who: "ada", At: at(2)}}},
		{"my failing checks, timed by the latest failure", with(mine, func(p *PR) {
			p.ChecksFailed = true
			p.Checks = []Check{failedCheck(2), {At: at(5)}, failedCheck(4)}
		}), false, false, []Signal{{Kind: ChecksFailing, At: at(4)}}},
		{"failing checks on someone else's PR are not mine to fix", with(theirs, func(p *PR) {
			p.ChecksFailed = true
			p.Checks = []Check{failedCheck(2)}
		}), false, false, nil},
		{"my PR with a merge conflict", with(mine, func(p *PR) { p.Mergeable = "CONFLICTING" }), false, false,
			[]Signal{{Kind: Conflict}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := Signals(tc.pr, "me", tc.requested, tc.mentioned); !reflect.DeepEqual(got, tc.want) {
				t.Errorf("got  %+v\nwant %+v", got, tc.want)
			}
		})
	}
}

func TestMentions(t *testing.T) {
	for _, tc := range []struct {
		body string
		want bool
	}{
		{"@me", true},
		{"thanks @Me!", true},
		{"(@me)", true},
		{"line\n@me, look", true},
		{"@meow", false},
		{"@me-too", false},
		{"me@me", false},
		{"@ada", false},
	} {
		t.Run(tc.body, func(t *testing.T) {
			if got := mentions(tc.body, "me"); got != tc.want {
				t.Errorf("mentions(%q) = %v, want %v", tc.body, got, tc.want)
			}
		})
	}
}
