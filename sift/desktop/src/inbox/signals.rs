//! What asks you to act on a PR, most urgent first.
use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::{Comment, Kind, Pr, Review, Signal, Thread};

/// Lists what asks `viewer` to act on `pr`, most urgent first. `requested` says a search found the
/// review requested of viewer or one of their teams; `mentioned` says their notification for `pr`
/// is about a mention.
pub fn signals(pr: &Pr, viewer: &str, requested: bool, mentioned: bool) -> Vec<Signal> {
    let mut signals = Vec::new();
    let mut add = |kind, who: &str, at, url: &str| signals.push(Signal { kind, who: who.into(), at, url: url.into(), count: 0 });
    let latest = latest_reviews(&pr.reviews);
    if pr.author.login == viewer {
        let mut approved_at = None;
        for review in latest.iter().filter(|review| review.author.login != viewer) {
            if review.author.is_bot() {
                add(Kind::BotReview, &review.author.login, review.submitted_at, "");
                continue;
            }
            let kind = match review.state.as_str() {
                "CHANGES_REQUESTED" => Kind::ChangesRequested,
                "APPROVED" => Kind::Approved,
                "COMMENTED" => Kind::Commented,
                _ => continue,
            };
            add(kind, &review.author.login, review.submitted_at, "");
            if kind == Kind::Approved {
                approved_at = approved_at.max(review.submitted_at);
            }
        }
        if approved_at.is_some() && pr.merge_state == "CLEAN" && !pr.is_draft {
            add(Kind::ReadyToMerge, "", approved_at, "");
        }
        if pr.checks_failed {
            add(Kind::ChecksFailing, "", last_failure(pr), "");
        }
        if pr.mergeable == "CONFLICTING" {
            add(Kind::Conflict, "", None, "");
        }
    } else if requested {
        let at = requested_at(pr, viewer);
        add(request_kind(pr, &latest, viewer, at), &pr.author.login, at, "");
    }
    let mut replies: HashMap<&str, usize> = HashMap::new();
    for comment in pr.threads.iter().filter_map(|thread| reply(thread, viewer)) {
        let Some(&at) = replies.get(comment.author.login.as_str()) else {
            replies.insert(&comment.author.login, signals.len());
            signals.push(Signal { kind: Kind::Reply, who: comment.author.login.clone(), at: comment.created_at, url: comment.url.clone(), count: 0 });
            continue;
        };
        let signal = &mut signals[at];
        signal.count = signal.count.max(1) + 1;
        if comment.created_at > signal.at {
            (signal.at, signal.url) = (comment.created_at, comment.url.clone());
        }
    }
    if let Some(comment) = last_mention(pr, viewer).filter(|_| mentioned) {
        signals.push(Signal { kind: Kind::Mention, who: comment.author.login, at: comment.created_at, url: comment.url, count: 0 });
    }
    signals.sort_by_key(|signal| (signal.kind, signal.at));
    signals
}

/// Each reviewer's last submitted review.
fn latest_reviews(reviews: &[Review]) -> Vec<&Review> {
    let mut latest: Vec<&Review> = Vec::new();
    for review in reviews.iter().filter(|review| review.state != "PENDING" && review.state != "DISMISSED") {
        latest.retain(|kept| kept.author.login != review.author.login);
        latest.push(review);
    }
    latest
}

/// How much a review requested of `viewer` at `at` still matters: less once colleagues reviewed,
/// least once the PR has the approvals it needs. A re-request after viewer's own review asks for
/// them by name, so it matters as much as a first request.
fn request_kind(pr: &Pr, latest: &[&Review], viewer: &str, at: Option<DateTime<Utc>>) -> Kind {
    let (mut reviewed, mut approved) = (false, false);
    for review in latest {
        if review.author.login == viewer && review.submitted_at < at {
            return Kind::Requested;
        }
        if review.author.login != viewer && review.author.login != pr.author.login && !review.author.is_bot() {
            reviewed = true;
            approved |= review.state == "APPROVED";
        }
    }
    if pr.review_decision == "APPROVED" || approved && pr.review_decision.is_empty() {
        Kind::RequestedApproved
    } else if reviewed {
        Kind::RequestedReviewed
    } else {
        Kind::Requested
    }
}

fn requested_at(pr: &Pr, viewer: &str) -> Option<DateTime<Utc>> {
    let asked = pr.review_requests.iter().filter(|request| request.reviewer == viewer || request.reviewer.starts_with("team:"));
    asked.map(|request| request.at).fold(pr.created_at, Ord::max)
}

fn last_failure(pr: &Pr) -> Option<DateTime<Utc>> {
    pr.checks.iter().filter(|check| check.failed).map(|check| check.at).fold(pr.head_committed_at, Ord::max)
}

/// The latest text a colleague wrote on `pr` that mentions `viewer`. A mention notification is no
/// help here: GitHub keeps its reason at mention while moving its time with every later push or
/// comment.
fn last_mention(pr: &Pr, viewer: &str) -> Option<Comment> {
    let description = Comment { author: pr.author.clone(), created_at: pr.created_at, url: pr.url.clone(), body: pr.body.clone() };
    let reviews = pr.reviews.iter().map(|review| Comment { author: review.author.clone(), created_at: review.submitted_at, url: review.url.clone(), body: review.body.clone() });
    let threads = pr.threads.iter().flat_map(|thread| thread.comments.iter().cloned());
    let written = std::iter::once(description).chain(pr.comments.iter().cloned()).chain(reviews).chain(threads);
    let mut last: Option<Comment> = None;
    for comment in written.filter(|comment| comment.author.login != viewer && mentions(&comment.body, viewer)) {
        if comment.created_at > last.as_ref().and_then(|last| last.created_at) {
            last = Some(comment);
        }
    }
    last
}

/// Whether `body` @-mentions `login`, which GitHub matches ignoring case.
fn mentions(body: &str, login: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let (body, wanted) = (body.to_ascii_lowercase(), format!("@{}", login.to_ascii_lowercase()));
    body.match_indices(&wanted).any(|(at, _)| {
        let before = body[..at].chars().next_back();
        let after = body[at + wanted.len()..].chars().next();
        before.is_none_or(|c| !word(c) && c != '@') && after.is_none_or(|c| !word(c))
    })
}

/// The last comment of an open thread `viewer` took part in, when a colleague wrote it.
fn reply<'a>(thread: &'a Thread, viewer: &str) -> Option<&'a Comment> {
    let last = thread.comments.last().filter(|_| !thread.is_resolved)?;
    let joined = thread.comments.iter().any(|comment| comment.author.login == viewer);
    (joined && last.author.login != viewer && !last.author.is_bot()).then_some(last)
}

#[cfg(test)]
pub(super) mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::inbox::{Actor, Check, ReviewRequest};

    pub fn at(hour: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2026, 12, 1, hour, 0, 0).unwrap())
    }

    pub fn person(login: &str) -> Actor {
        Actor { login: login.into(), kind: "User".into() }
    }

    pub fn bot(login: &str) -> Actor {
        Actor { login: login.into(), kind: "Bot".into() }
    }

    pub fn review(by: &Actor, state: &str, hour: u32) -> Review {
        Review { author: by.clone(), state: state.into(), submitted_at: at(hour), ..Review::default() }
    }

    pub fn said(by: &Actor, hour: u32, body: &str) -> Comment {
        Comment { author: by.clone(), created_at: at(hour), url: format!("comment-{}", by.login), body: body.into() }
    }

    fn thread(resolved: bool, comments: &[Comment]) -> Thread {
        Thread { is_resolved: resolved, comments: comments.to_vec() }
    }

    fn request(reviewer: &str, hour: u32) -> ReviewRequest {
        ReviewRequest { reviewer: reviewer.into(), at: at(hour) }
    }

    fn failed(hour: u32) -> Check {
        Check { failed: true, at: at(hour) }
    }

    fn signal(kind: Kind, who: &str, at: Option<DateTime<Utc>>) -> Signal {
        Signal { kind, who: who.into(), at, url: String::new(), count: 0 }
    }

    #[test]
    fn signals_say_what_asks_you_to_act() {
        let (me, ada, bob, rabbit, stamp) = (person("me"), person("ada"), person("bob"), bot("coderabbitai"), bot("stamp"));
        let mine = Pr { author: me.clone(), head_committed_at: at(1), created_at: at(0), ..Pr::default() };
        let theirs = Pr { author: ada.clone(), ..mine.clone() };
        let with = |pr: &Pr, change: &dyn Fn(&mut Pr)| {
            let mut pr = pr.clone();
            change(&mut pr);
            pr
        };
        let reply = |who: &Actor, hour, count| Signal { url: format!("comment-{}", who.login), count, ..signal(Kind::Reply, &who.login, at(hour)) };
        let mention = |who: &str, hour, url: &str| Signal { url: url.into(), ..signal(Kind::Mention, who, at(hour)) };
        let cases: Vec<(&str, Pr, bool, bool, Vec<Signal>)> = vec![
            ("nothing to do on someone else's PR", theirs.clone(), false, false, vec![]),
            ("review requested by name", with(&theirs, &|p| p.review_requests = vec![request("me", 3), request("bob", 4)]), true, false,
                vec![signal(Kind::Requested, "ada", at(3))]),
            ("review requested from a team counts like a personal request", with(&theirs, &|p| p.review_requests = vec![request("team:web", 5)]), true, false,
                vec![signal(Kind::Requested, "ada", at(5))]),
            ("request without a timeline event falls back to the PR's creation", theirs.clone(), true, false,
                vec![signal(Kind::Requested, "ada", at(0))]),
            ("a push after my review waits for a re-request", with(&theirs, &|p| {
                p.reviews = vec![review(&me, "CHANGES_REQUESTED", 2)];
                p.head_committed_at = at(3);
            }), false, false, vec![]),
            ("a re-request after a push asks for my review again", with(&theirs, &|p| {
                p.reviews = vec![review(&me, "CHANGES_REQUESTED", 2)];
                p.head_committed_at = at(3);
                p.review_requests = vec![request("me", 4)];
            }), true, false, vec![signal(Kind::Requested, "ada", at(4))]),
            ("a request colleagues reviewed without approving", with(&theirs, &|p| p.reviews = vec![review(&bob, "CHANGES_REQUESTED", 2)]), true, false,
                vec![signal(Kind::RequestedReviewed, "ada", at(0))]),
            ("one approval of two required is only reviewed", with(&theirs, &|p| {
                p.reviews = vec![review(&bob, "APPROVED", 2)];
                p.review_decision = "REVIEW_REQUIRED".into();
            }), true, false, vec![signal(Kind::RequestedReviewed, "ada", at(0))]),
            ("a request the PR no longer needs, its approvals met", with(&theirs, &|p| {
                p.reviews = vec![review(&bob, "APPROVED", 2)];
                p.review_decision = "APPROVED".into();
            }), true, false, vec![signal(Kind::RequestedApproved, "ada", at(0))]),
            ("an approval where the repo requires none", with(&theirs, &|p| p.reviews = vec![review(&bob, "APPROVED", 2)]), true, false,
                vec![signal(Kind::RequestedApproved, "ada", at(0))]),
            ("bot and author reviews leave a request unreviewed", with(&theirs, &|p| p.reviews = vec![review(&stamp, "APPROVED", 2), review(&ada, "COMMENTED", 3)]), true, false,
                vec![signal(Kind::Requested, "ada", at(0))]),
            ("a re-request after my review stays urgent though approved", with(&theirs, &|p| {
                p.reviews = vec![review(&me, "COMMENTED", 2), review(&bob, "APPROVED", 3)];
                p.review_decision = "APPROVED".into();
                p.review_requests = vec![request("me", 4)];
            }), true, false, vec![signal(Kind::Requested, "ada", at(4))]),
            ("reply in a thread I commented in", with(&theirs, &|p| p.threads = vec![thread(false, &[said(&bob, 1, ""), said(&me, 2, ""), said(&ada, 3, "")])]), false, false,
                vec![reply(&ada, 3, 0)]),
            ("several replies from one colleague collapse into the latest", with(&theirs, &|p| p.threads = vec![
                thread(false, &[said(&me, 1, ""), said(&ada, 4, "")]),
                thread(false, &[said(&me, 1, ""), said(&bob, 2, "")]),
                thread(false, &[said(&me, 1, ""), said(&ada, 3, "")]),
            ]), false, false, vec![reply(&bob, 2, 0), reply(&ada, 4, 2)]),
            ("my own last word is not a reply", with(&theirs, &|p| p.threads = vec![thread(false, &[said(&ada, 1, ""), said(&me, 2, "")])]), false, false, vec![]),
            ("resolved threads and bot replies are quiet", with(&theirs, &|p| p.threads = vec![
                thread(true, &[said(&me, 1, ""), said(&ada, 2, "")]),
                thread(false, &[said(&me, 1, ""), said(&rabbit, 2, "")]),
            ]), false, false, vec![]),
            ("threads I never joined are quiet", with(&theirs, &|p| p.threads = vec![thread(false, &[said(&bob, 1, ""), said(&ada, 2, "")])]), false, false, vec![]),
            ("mentioned, timed by the latest mention wherever it was written", with(&theirs, &|p| {
                p.body = "cc @me".into();
                p.comments = vec![said(&bob, 2, "@me what do you think?"), said(&ada, 7, "pushed a fix")];
                p.threads = vec![thread(false, &[said(&bob, 3, "ask @me")])];
                p.reviews = vec![Review { url: "review".into(), body: "over to you, @me.".into(), ..review(&bob, "COMMENTED", 5) }];
            }), false, true, vec![mention("bob", 5, "review")]),
            ("a mention in the PR description", with(&theirs, &|p| (p.body, p.url) = ("Hi @me".into(), "pr".into())), false, true,
                vec![mention("ada", 0, "pr")]),
            ("no mention found where the notification claims one", with(&theirs, &|p| p.comments = vec![said(&ada, 2, "pushed")]), false, true, vec![]),
            ("a mention without a mention notification", with(&theirs, &|p| p.comments = vec![said(&ada, 2, "@me")]), false, false, vec![]),
            ("mentioning myself", with(&theirs, &|p| p.comments = vec![said(&me, 2, "note to @me")]), false, true, vec![]),
            ("colleague reviews on my PR, latest per reviewer, mine and pending skipped", with(&mine, &|p| p.reviews = vec![
                review(&ada, "COMMENTED", 2), review(&ada, "CHANGES_REQUESTED", 3),
                review(&bob, "APPROVED", 4), review(&me, "COMMENTED", 5), review(&bob, "PENDING", 6),
            ]), false, false, vec![signal(Kind::ChangesRequested, "ada", at(3)), signal(Kind::Approved, "bob", at(4))]),
            ("a colleague's plain comment review", with(&mine, &|p| p.reviews = vec![review(&ada, "COMMENTED", 2)]), false, false,
                vec![signal(Kind::Commented, "ada", at(2))]),
            ("bot reviews on my PR rank below colleagues' reviews", with(&mine, &|p| p.reviews = vec![
                review(&rabbit, "COMMENTED", 2), review(&stamp, "APPROVED", 3), review(&ada, "COMMENTED", 4),
            ]), false, false, vec![
                signal(Kind::Commented, "ada", at(4)), signal(Kind::BotReview, "coderabbitai", at(2)), signal(Kind::BotReview, "stamp", at(3)),
            ]),
            ("my approved and clean PR is ready to merge", with(&mine, &|p| {
                p.reviews = vec![review(&ada, "APPROVED", 2), review(&bob, "APPROVED", 3)];
                p.merge_state = "CLEAN".into();
            }), false, false, vec![
                signal(Kind::Approved, "ada", at(2)), signal(Kind::Approved, "bob", at(3)), signal(Kind::ReadyToMerge, "", at(3)),
            ]),
            ("a bot approval alone does not make it ready", with(&mine, &|p| {
                p.reviews = vec![review(&stamp, "APPROVED", 2)];
                p.merge_state = "CLEAN".into();
            }), false, false, vec![signal(Kind::BotReview, "stamp", at(2))]),
            ("a draft is never ready to merge", with(&mine, &|p| {
                p.reviews = vec![review(&ada, "APPROVED", 2)];
                p.merge_state = "CLEAN".into();
                p.is_draft = true;
            }), false, false, vec![signal(Kind::Approved, "ada", at(2))]),
            ("my failing checks, timed by the latest failure", with(&mine, &|p| {
                p.checks_failed = true;
                p.checks = vec![failed(2), Check { failed: false, at: at(5) }, failed(4)];
            }), false, false, vec![signal(Kind::ChecksFailing, "", at(4))]),
            ("failing checks on someone else's PR are not mine to fix", with(&theirs, &|p| {
                p.checks_failed = true;
                p.checks = vec![failed(2)];
            }), false, false, vec![]),
            ("my PR with a merge conflict", with(&mine, &|p| p.mergeable = "CONFLICTING".into()), false, false, vec![signal(Kind::Conflict, "", None)]),
        ];
        for (name, pr, requested, mentioned, want) in cases {
            assert_eq!(signals(&pr, "me", requested, mentioned), want, "{name}");
        }
    }

    #[test]
    fn mentions_match_the_login_alone_ignoring_case() {
        for (body, want) in [
            ("@me", true), ("thanks @Me!", true), ("(@me)", true), ("line\n@me, look", true),
            ("@meow", false), ("@me-too", false), ("me@me", false), ("@ada", false), ("@@me", false),
        ] {
            assert_eq!(mentions(body, "me"), want, "{body}");
        }
    }
}
