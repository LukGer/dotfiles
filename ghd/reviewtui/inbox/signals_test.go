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

func failedCheck(hour int) Check { return Check{Failed: true, At: at(hour)} }

func TestSignals(t *testing.T) {
	mine := PR{Author: me, HeadCommittedAt: at(1), CreatedAt: at(0)}
	theirs := PR{Author: ada, HeadCommittedAt: at(1), CreatedAt: at(0)}
	with := func(pr PR, change func(*PR)) PR { change(&pr); return pr }

	for _, tc := range []struct {
		name      string
		pr        PR
		requested bool
		mentioned time.Time
		want      []Signal
	}{
		{"nothing to do on someone else's PR", theirs, false, time.Time{}, nil},
		{"review requested by name", with(theirs, func(p *PR) {
			p.ReviewRequests = []ReviewRequest{{Reviewer: "me", At: at(3)}, {Reviewer: "bob", At: at(4)}}
		}), true, time.Time{}, []Signal{{Kind: Requested, Who: "ada", At: at(3)}}},
		{"review requested from a team counts like a personal request", with(theirs, func(p *PR) {
			p.ReviewRequests = []ReviewRequest{{Reviewer: "team:web", At: at(5)}}
		}), true, time.Time{}, []Signal{{Kind: Requested, Who: "ada", At: at(5)}}},
		{"request without a timeline event falls back to the PR's creation", theirs, true, time.Time{},
			[]Signal{{Kind: Requested, Who: "ada", At: at(0)}}},
		{"author pushed after I requested changes", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "CHANGES_REQUESTED", 2)}
			p.HeadCommittedAt = at(3)
		}), false, time.Time{}, []Signal{{Kind: PushedSinceReview, Who: "ada", At: at(3)}}},
		{"author pushed after I commented", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "COMMENTED", 2)}
			p.HeadCommittedAt = at(3)
		}), false, time.Time{}, []Signal{{Kind: PushedSinceReview, Who: "ada", At: at(3)}}},
		{"author pushed after I approved", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "APPROVED", 2)}
			p.HeadCommittedAt = at(3)
		}), false, time.Time{}, nil},
		{"no push since my review", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "CHANGES_REQUESTED", 2)}
		}), false, time.Time{}, nil},
		{"a re-request replaces the push signal", with(theirs, func(p *PR) {
			p.Reviews = []Review{review(me, "CHANGES_REQUESTED", 2)}
			p.HeadCommittedAt = at(3)
			p.ReviewRequests = []ReviewRequest{{Reviewer: "me", At: at(4)}}
		}), true, time.Time{}, []Signal{{Kind: Requested, Who: "ada", At: at(4)}}},
		{"reply in a thread I commented in", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(bob, 1), comment(me, 2), comment(ada, 3))}
		}), false, time.Time{}, []Signal{{Kind: Reply, Who: "ada", At: at(3), URL: comment(ada, 3).URL}}},
		{"several replies from one colleague collapse into the latest", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(me, 1), comment(ada, 4)), thread(false, comment(me, 1), comment(bob, 2)), thread(false, comment(me, 1), comment(ada, 3))}
		}), false, time.Time{}, []Signal{
			{Kind: Reply, Who: "bob", At: at(2), URL: comment(bob, 2).URL},
			{Kind: Reply, Who: "ada", At: at(4), URL: comment(ada, 4).URL, Count: 2},
		}},
		{"my own last word is not a reply", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(ada, 1), comment(me, 2))}
		}), false, time.Time{}, nil},
		{"resolved threads and bot replies are quiet", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(true, comment(me, 1), comment(ada, 2)), thread(false, comment(me, 1), comment(rabbit, 2))}
		}), false, time.Time{}, nil},
		{"threads I never joined are quiet", with(theirs, func(p *PR) {
			p.Threads = []Thread{thread(false, comment(bob, 1), comment(ada, 2))}
		}), false, time.Time{}, nil},
		{"mentioned", theirs, false, at(6), []Signal{{Kind: Mention, At: at(6)}}},
		{"colleague reviews on my PR, latest per reviewer, mine and pending skipped", with(mine, func(p *PR) {
			p.Reviews = []Review{
				review(ada, "COMMENTED", 2), review(ada, "CHANGES_REQUESTED", 3),
				review(bob, "APPROVED", 4), review(me, "COMMENTED", 5), review(bob, "PENDING", 6),
			}
		}), false, time.Time{}, []Signal{
			{Kind: ChangesRequested, Who: "ada", At: at(3)},
			{Kind: Approved, Who: "bob", At: at(4)},
		}},
		{"a colleague's plain comment review", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "COMMENTED", 2)}
		}), false, time.Time{}, []Signal{{Kind: Commented, Who: "ada", At: at(2)}}},
		{"bot reviews on my PR rank last", with(mine, func(p *PR) {
			p.Reviews = []Review{review(rabbit, "COMMENTED", 2), review(stampBot, "APPROVED", 3)}
		}), false, time.Time{}, []Signal{
			{Kind: BotReview, Who: "coderabbitai", At: at(2)},
			{Kind: BotReview, Who: "stamp", At: at(3)},
		}},
		{"my approved and clean PR is ready to merge", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "APPROVED", 2), review(bob, "APPROVED", 3)}
			p.MergeState = "CLEAN"
		}), false, time.Time{}, []Signal{
			{Kind: Approved, Who: "ada", At: at(2)},
			{Kind: Approved, Who: "bob", At: at(3)},
			{Kind: ReadyToMerge, At: at(3)},
		}},
		{"a bot approval alone does not make it ready", with(mine, func(p *PR) {
			p.Reviews = []Review{review(stampBot, "APPROVED", 2)}
			p.MergeState = "CLEAN"
		}), false, time.Time{}, []Signal{{Kind: BotReview, Who: "stamp", At: at(2)}}},
		{"a draft is never ready to merge", with(mine, func(p *PR) {
			p.Reviews = []Review{review(ada, "APPROVED", 2)}
			p.MergeState = "CLEAN"
			p.IsDraft = true
		}), false, time.Time{}, []Signal{{Kind: Approved, Who: "ada", At: at(2)}}},
		{"my failing checks, timed by the latest failure", with(mine, func(p *PR) {
			p.ChecksFailed = true
			p.Checks = []Check{failedCheck(2), {At: at(5)}, failedCheck(4)}
		}), false, time.Time{}, []Signal{{Kind: ChecksFailing, At: at(4)}}},
		{"failing checks on someone else's PR are not mine to fix", with(theirs, func(p *PR) {
			p.ChecksFailed = true
			p.Checks = []Check{failedCheck(2)}
		}), false, time.Time{}, nil},
		{"my PR with a merge conflict", with(mine, func(p *PR) { p.Mergeable = "CONFLICTING" }), false, time.Time{},
			[]Signal{{Kind: Conflict}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := Signals(tc.pr, "me", tc.requested, tc.mentioned); !reflect.DeepEqual(got, tc.want) {
				t.Errorf("got  %+v\nwant %+v", got, tc.want)
			}
		})
	}
}
