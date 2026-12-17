package inbox

import (
	"slices"
	"testing"
)

func TestUnread(t *testing.T) {
	requested := PR{Repo: "o/r", Number: 1, Author: ada, CreatedAt: at(5)}
	for _, tc := range []struct {
		name   string
		thread Notification
		mark   Mark
		said   []Comment
		unread bool
	}{
		{"never read", Notification{}, Mark{}, nil, true},
		{"read on GitHub after the signal", Notification{LastReadAt: at(6)}, Mark{}, nil, false},
		{"read on GitHub before the signal", Notification{LastReadAt: at(4)}, Mark{}, nil, true},
		{"read in ghd without a GitHub thread", Notification{}, Mark{Read: at(6)}, nil, false},
		{"marked unread in ghd after reading", Notification{LastReadAt: at(6)}, Mark{Unread: at(7)}, nil, true},
		{"read on GitHub after marking unread", Notification{LastReadAt: at(8)}, Mark{Unread: at(7)}, nil, false},
		{"a mention after reading", Notification{Reason: "mention", LastReadAt: at(6)}, Mark{},
			[]Comment{said(bob, 9, "@me")}, true},
		{"a push after reading an old mention", Notification{Reason: "mention", LastReadAt: at(6)}, Mark{},
			[]Comment{said(bob, 4, "@me")}, false},
		{"activity that is no mention does not count", Notification{Reason: "subscribed", LastReadAt: at(6)}, Mark{},
			[]Comment{said(bob, 9, "@me")}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			pr := requested
			pr.Comments = tc.said
			rows := Build([]PR{pr}, map[string]bool{"o/r#1": true},
				map[string]Notification{"o/r#1": tc.thread}, map[string]Mark{"o/r#1": tc.mark}, "me")
			if len(rows) != 1 || rows[0].Unread != tc.unread {
				t.Fatalf("rows %+v, want unread %v", rows, tc.unread)
			}
		})
	}
}

func TestBuildOrdersBotsLastThenUnreadThenUrgencyThenRecency(t *testing.T) {
	pr := func(number int, author Actor, change func(*PR)) PR {
		p := PR{Repo: "o/r", Number: number, Author: author, CreatedAt: at(0), HeadCommittedAt: at(0)}
		change(&p)
		return p
	}
	prs := []PR{
		pr(1, me, func(p *PR) { p.Reviews = []Review{review(rabbit, "COMMENTED", 9)} }),
		pr(2, ada, func(p *PR) {}),
		pr(3, me, func(p *PR) { p.Reviews = []Review{review(ada, "APPROVED", 3)} }),
		pr(4, me, func(p *PR) { p.Reviews = []Review{review(bob, "CHANGES_REQUESTED", 2)} }),
		pr(5, bob, func(p *PR) { p.CreatedAt = at(4) }),
		pr(6, ada, func(p *PR) { p.CreatedAt = at(1) }),
		pr(7, ada, func(p *PR) {}),
		pr(8, me, func(p *PR) { p.Reviews = []Review{review(ada, "COMMENTED", 1)} }),
		pr(9, bob, func(p *PR) { p.CreatedAt, p.Reviews = at(5), []Review{review(ada, "APPROVED", 6)} }),
	}
	requested := map[string]bool{"o/r#5": true, "o/r#6": true, "o/r#9": true}
	read := map[string]Notification{"o/r#6": {LastReadAt: at(2)}, "o/r#8": {LastReadAt: at(2)}}
	rows := Build(prs, requested, read, nil, "me")

	var got []int
	for _, r := range rows {
		got = append(got, r.PR.Number)
	}
	if want := []int{5, 9, 4, 3, 6, 8, 1}; !slices.Equal(got, want) {
		t.Fatalf("order %v, want %v", got, want)
	}
}

func TestHiddenRowsSortLastAndResurfaceOnNewSignal(t *testing.T) {
	prs := []PR{
		{Repo: "o/r", Number: 1, Author: ada, CreatedAt: at(5)},
		{Repo: "o/r", Number: 2, Author: me, Reviews: []Review{review(rabbit, "COMMENTED", 4)}},
		{Repo: "o/r", Number: 3, Author: bob, CreatedAt: at(1)},
		{Repo: "o/r", Number: 4, Author: ada, CreatedAt: at(2), ReviewRequests: []ReviewRequest{{Reviewer: "me", At: at(8)}}},
	}
	requested := map[string]bool{"o/r#1": true, "o/r#3": true, "o/r#4": true}
	marks := map[string]Mark{
		"o/r#1": {Hidden: at(6), Read: at(6)},
		"o/r#4": {Hidden: at(6), Read: at(6)},
	}
	rows := Build(prs, requested, nil, marks, "me")

	var got []int
	for _, r := range rows {
		got = append(got, r.PR.Number)
	}
	// #4 got re-requested at 8 (after hidden at 6), so it moves back up unread; #1 stays hidden at the bottom.
	if want := []int{4, 3, 2, 1}; !slices.Equal(got, want) {
		t.Fatalf("order %v, want %v", got, want)
	}
	if rows[0].Hidden || !rows[0].Unread {
		t.Fatalf("resurfaced row #4 = %+v, want Hidden=false Unread=true", rows[0])
	}
	if !rows[3].Hidden || rows[3].Unread {
		t.Fatalf("hidden row #1 = %+v, want Hidden=true Unread=false", rows[3])
	}
}
