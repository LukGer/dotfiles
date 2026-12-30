use super::inbox::tally_note;
use super::posting::post_summary;
use super::*;
use crate::app::choices::Choice;
use crate::post::{Posted, Submission};
use crate::inbox::Update;
use crate::protocol::Event;
use crate::store::{Decision, Finding, Findings, Meta, Review, Tally};
use crate::visual::{Run, Shot, Source};
use crate::visual_run::Log;

/// A review that an agent wrote of a PR, with a finding for each decision.
fn review_of(number: u64, sha: &str, decisions: &[Option<Decision>]) -> Review {
    let meta = Meta { key: PrKey::new("o/r", number), tool: "opencode".into(), sha: sha.into(), ..Meta::at(chrono::NaiveDateTime::default()) };
    let findings = decisions.iter().map(|decision| finding(*decision)).collect();
    Review { id: format!("review of {number}"), meta, findings: Findings { findings, ..Findings::default() }, saved_at: Some(std::time::SystemTime::now()), ..Review::default() }
}

impl App {
    fn sent(&mut self) -> Vec<Command> {
        match &mut self.link {
            Link::Off(sent) => std::mem::take(sent),
            Link::Server { .. } => unreachable!("tests have no server"),
        }
    }
}

#[test]
fn a_visual_review_that_waits_takes_a_reply() {
    let key = PrKey::new("o/r", 1);
    let mut app = inbox_of(1);
    app.take_captures(BTreeMap::from([(key.clone(), Status::Waiting("Stop it?".into()))]));
    app.go_to(Tab::Screens);
    app.run(Action::Answer, &mut Tx::default());
    app.pr.as_mut().unwrap().draft.as_mut().unwrap().edit = TextEdit::new("Yes");
    app.sent();
    app.save_draft();
    assert!(app.capturing(&key) && app.pr.as_ref().unwrap().draft.is_none());
    assert_eq!(app.sent(), [Command::Capture { key, start: crate::visual_run::Start::Reply("Yes".into()) }]);
}

#[test]
fn output_that_came_together_still_moves_in_line_by_line() {
    let key = PrKey::new("o/r", 1);
    let log = |lines: usize| BTreeMap::from([(key.clone(), Status::Running(Log { lines: (0..lines).map(|line| (line, line.to_string())).collect() }))]);
    let mut app = App::new(None);
    for (captures, step) in [(log(1), "0"), (log(4), "1"), (log(4), "2"), (log(4), "3"), (log(4), "3")] {
        app.take_captures(captures);
        assert_eq!(app.capture_step(&key).as_deref(), Some(step));
    }
}

/// The news that comes in while the server has not taken what you did is older than that.
#[test]
fn news_waits_until_the_server_knows_what_you_did() {
    let mut app = inbox_of(1);
    let key = app.chosen().unwrap();
    reviewed(&mut app, &[None], 0);
    let (old, mut new) = (app.prs[&key].clone(), app.prs[&key].clone());
    new.reviews[0].findings.findings[0].decision = Some(Decision::Keep);
    app.read(1);
    app.unsent = 1;
    app.decide(Decision::Keep);
    let decision = |app: &App| app.pr.as_ref().unwrap().findings().findings[0].decision;
    app.hear(Event::Pr(old));
    assert_eq!(decision(&app), Some(Decision::Keep));
    app.hear(Event::Pr(new));
    app.unsent = 0;
    for event in std::mem::take(&mut app.held) { app.hear(event); }
    assert_eq!(decision(&app), Some(Decision::Keep));
}

#[test]
fn stepping_stops_at_the_ends() {
    use Step::*;
    for (at, step, len, next) in [(0, Next, 3, 1), (2, Next, 3, 2), (1, Previous, 3, 0), (0, Previous, 3, 0), (0, Next, 0, 0), (0, Last, 3, 2), (2, First, 3, 0), (0, Last, 0, 0)] {
        assert_eq!(step.from(at, len), next, "{step:?} from {at} of {len}");
    }
}

fn finding(decision: Option<Decision>) -> Finding {
    Finding { decision, ..serde_json::from_str(r#"{"file":"a.rs","line":1,"category":"bug","severity":"P2","title":"t","comment":"c"}"#).unwrap() }
}

/// An inbox of unread PRs that ask for a review, numbered from 1.
fn inbox_of(count: u64) -> App {
    let mut app = App::new(None);
    let row = |number| format!(r#"{{"pr":{{"Repo":"o/r","Number":{number},"Title":"t"}},"signals":[{{"kind":"review requested"}}],"unread":true}}"#);
    let rows = (1..=count).map(row).collect::<Vec<_>>().join(",");
    app.take_update(Update { rows: Some(serde_json::from_str(&format!("[{rows}]")).unwrap()), reloaded: true, ..Update::default() });
    app
}

/// Opens a review of the chosen PR by an agent, with a finding for each decision, and this many
/// screens to look at.
fn reviewed(app: &mut App, decisions: &[Option<Decision>], screens: usize) {
    reviewed_at("", app, decisions, screens);
}

fn reviewed_at(sha: &str, app: &mut App, decisions: &[Option<Decision>], screens: usize) {
    let key = app.chosen().unwrap();
    let review = review_of(key.number, sha, decisions);
    app.hear(Event::Pr(Dossier { reviews: vec![review.clone()], ..Dossier { key: key.clone(), ..Dossier::default() } }));
    app.open_review(key, Some(review));
    capture(app, screens);
}

fn state(app: &App) -> (u64, bool, Vec<u64>) {
    let unread = app.inbox.iter().filter(|row| row.unread).map(|row| row.pr.number);
    (app.pr.as_ref().map_or(0, |open| open.key.number), app.in_detail_mode(), unread.collect())
}

#[test]
fn enter_checks_the_reviewed_commit_even_when_dates_are_missing() {
    for (sha, reviews, summary) in [("older", true, false), ("current", false, true)] {
        let mut app = inbox_of(1);
        app.inbox[0].pr.head_sha = "current".into();
        reviewed_at(sha, &mut app, &[], 0);
        app.run(Action::Open, &mut Tx::default());
        assert_eq!((app.is_running(&PrKey::new("o/r", 1)), app.pr.as_ref().unwrap().is_summary()), (reviews, summary));
        assert!(app.posting.is_none() && !app.menu);
    }
}

#[test]
fn another_model_reviews_the_pr_or_takes_the_instructions_or_chat_in_progress() {
    for (opened, search, steps, used, reviews) in [
        (None, "", 0, "claude-agent/opus", true),
        (None, "", 2, "vercel/alibaba/qwen3.8-max", true),
        (None, "MAX vercel", 0, "vercel/alibaba/qwen3.8-max", true),
        (Some(Action::Instruct), "fast", 0, "openai/gpt-6.3-astra-fast", false),
        (Some(Action::Chat), "fast", 0, "openai/gpt-6.3-astra-fast", false),
    ] {
        let mut app = inbox_of(1);
        let mut tx = Tx::default();
        app.models = vec!["claude-agent/opus#high".into()];
        app.catalog = ["claude-agent/opus", "openai/gpt-6.3-astra-fast", "vercel/alibaba/qwen3.8-max"].map(String::from).into();
        let key = app.chosen().unwrap();
        if let Some(action) = opened { app.run(action, &mut tx); }
        let other = keys::active(&app).into_iter().find(|binding| binding.action == Action::OtherModel).expect("a key leads to the other models");
        app.run(other.action, &mut tx);
        app.picker.as_mut().unwrap().search.text = search.into();
        for _ in 0..steps { app.run(Action::Next, &mut tx); }
        app.run(Action::UseModel, &mut tx);
        let model = if opened == Some(Action::Chat) { app.chats[&key].model } else { app.model };
        assert_eq!((app.models[model].as_str(), app.is_running(&key), app.picker.is_none()), (used, reviews, true), "{opened:?} {search}");
    }
}

#[test]
fn leaving_the_model_picker_or_finding_nothing_starts_no_review() {
    for (search, action, open) in [("", Action::Back, false), ("no such model", Action::UseModel, true)] {
        let mut app = inbox_of(1);
        let mut tx = Tx::default();
        app.catalog = vec!["claude-agent/opus".into()];
        app.run(Action::OtherModel, &mut tx);
        app.picker.as_mut().unwrap().search.text = search.into();
        app.run(action, &mut tx);
        assert_eq!((app.picker.is_some(), app.is_running(&app.chosen().unwrap())), (open, false), "{search}");
    }
}

#[test]
fn successful_submission_returns_to_the_next_request() {
    for submission in [Submission::Approve, Submission::Comment, Submission::Pending] {
        let mut app = inbox_of(2);
        reviewed(&mut app, &[Some(Decision::Keep)], 0);
        app.read(1);
        let key = app.chosen().unwrap();
        app.ask_to_post();
        app.finish_post(&key, submission, Ok(Posted {
            submitted: submission != Submission::Pending, posted: vec![0], ..Default::default()
        }));
        assert!(!app.in_detail_mode());
        assert_eq!(state(&app), (2, false, vec![2]));
        assert!(app.posting.is_none());
    }
}

#[test]
fn partial_submission_keeps_the_message_and_retry_target() {
    let mut app = inbox_of(1);
    let key = app.chosen().unwrap();
    app.ask_to_post();
    let dialog = app.posting.as_mut().unwrap();
    dialog.sending = true;
    dialog.message.text = "My note".into();
    app.back();
    app.finish_post(&key, Submission::Approve, Ok(Posted {
        message: "Still pending".into(), retry: Some("review".into()), ..Default::default()
    }));
    let dialog = app.posting.unwrap();
    assert_eq!(dialog.retry.as_deref(), Some("review"));
    assert_eq!(dialog.message.text, "My note");
    assert_eq!(dialog.error.as_deref(), Some("Still pending"));
    assert!(!dialog.sending);
}

#[test]
fn chat_preserves_the_origin_and_isolates_each_pr() {
    let mut app = inbox_of(2);
    let mut tx = Tx::default();
    app.run(Action::View(Tab::Changes), &mut tx);
    app.run(Action::Chat, &mut tx);
    app.chat_mut().unwrap().input.text = "Why here?".into();
    app.back();
    assert_eq!(app.tab, Tab::Changes);
    app.back();
    app.show(PrKey::new("o/r", 2));
    app.run(Action::Chat, &mut tx);
    assert!(app.chat_mut().unwrap().input.text.is_empty());
    app.back();
    app.show(PrKey::new("o/r", 1));
    app.run(Action::Chat, &mut tx);
    assert_eq!(app.chat_mut().unwrap().input.text, "Why here?");
}

#[test]
fn rewrite_survives_escape_and_undo_returns_from_summary() {
    let mut app = inbox_of(1);
    let mut tx = Tx::default();
    reviewed(&mut app, &[None], 0);
    app.read(1);
    app.run(Action::Edit, &mut tx);
    app.pr.as_mut().unwrap().draft.as_mut().unwrap().edit.text = "Rewritten".into();
    app.back();
    app.run(Action::Edit, &mut tx);
    app.save_draft();
    assert_eq!(app.pr.as_ref().unwrap().current(), Some(0));
    app.run(Action::Last, &mut tx);
    app.undo();
    let open = app.pr.unwrap();
    assert_eq!(open.current(), Some(0));
    assert_eq!(open.findings().findings[0].comment, "Rewritten");
    assert!(open.findings().findings[0].decision.is_none());
}

#[test]
fn arrows_always_navigate_inbox_on_overview_and_detail_hides_sidebar() {
    use Action::*;
    let mut tx = Tx::default();
    let mut app = inbox_of(3);
    for (action, shown) in [
        (Next, (2, false, vec![1, 2, 3])),
        (MarkRead(true), (2, false, vec![1, 3])),
        (MarkRead(false), (2, false, vec![1, 2, 3])),
        (Last, (3, false, vec![1, 2, 3])),
        (View(Tab::Changes), (3, true, vec![1, 2])),
        (Back, (3, false, vec![1, 2])),
        (Previous, (2, false, vec![1, 2])),
        (ReadAll, (2, false, vec![])),
    ] {
        app.run(action, &mut tx);
        assert_eq!(state(&app), shown, "after {action:?}");
    }
}

#[test]
fn enter_starts_a_wanted_review_and_goes_on_with_one_but_never_leaves_sift() {
    let pending = [None];
    let decided = [Some(Decision::Skip)];
    for (kind, at, review, cursor, tab, reviews) in [
        ("review requested", "2020", None, 0, Tab::Findings, true),
        ("reply", "2020", None, 0, Tab::Changes, false),
        ("review requested", "2090", Some(&pending), 1, Tab::Findings, false),
        ("review requested", "2020", Some(&decided), 2, Tab::Findings, false),
        ("reply", "2020", Some(&pending), 1, Tab::Findings, false),
        ("reply", "2090", Some(&pending), 1, Tab::Findings, false),
    ] {
        let mut app = inbox_of(1);
        app.inbox[0].signals[0] = serde_json::from_str(&format!(r#"{{"kind":"{kind}","at":"{at}-01-01T00:00:00Z"}}"#)).unwrap();
        if let Some(decisions) = review { reviewed(&mut app, decisions, 0); }
        app.run(Action::Open, &mut Tx::default());
        assert_eq!(
            (app.pr.as_ref().unwrap().cursor, app.tab, app.is_running(&PrKey::new("o/r", 1))),
            (cursor, tab, reviews),
            "{kind} {at}"
        );
        assert!(!app.menu && app.posting.is_none(), "{kind} {at}");
    }
}

#[test]
fn enter_reads_the_changes_of_a_pr_that_is_not_in_the_inbox() {
    let mut app = inbox_of(1);
    let key = PrKey::new("o/r", 9);
    app.open(key.clone());
    app.run(Action::Open, &mut Tx::default());
    assert_eq!((app.tab, app.is_running(&key)), (Tab::Changes, false));
}

#[test]
fn a_running_review_can_be_cancelled_once() {
    let mut app = inbox_of(1);
    let key = app.chosen().unwrap();
    let cancel = |app: &App| keys::active(app).into_iter().find(|binding| binding.keys == ["x"]).map(|binding| binding.action);
    assert_eq!(cancel(&app), None);
    app.hear(Event::Running(vec![(key.clone(), Running::default())]));
    assert_eq!(cancel(&app), Some(Action::CancelReview));
    app.sent();
    for _ in 0..2 {
        app.run(Action::CancelReview, &mut Tx::default());
    }
    assert_eq!(app.sent().into_iter().filter(|command| *command == Command::CancelReview(key.clone())).count(), 1);
    app.hear(Event::Running(vec![]));
    assert!(app.cancelling_reviews.is_empty() && cancel(&app).is_none());
}

#[test]
fn failed_reviews_are_all_shown_and_confirmed() {
    let mut app = inbox_of(2);
    app.sent();
    let keys = [1, 2].map(|number| PrKey::new("o/r", number));
    for key in &keys {
        app.hear(Event::ReviewFailed { key: key.clone(), text: format!("{} failed", key.short()) });
    }
    let notice = app.notice.as_ref().unwrap();
    assert!(notice.failed && keys.iter().all(|key| notice.text.contains(&key.short())), "{}", notice.text);
    assert_eq!(app.sent(), keys.map(Command::FailureSeen));
}

#[test]
fn moving_into_review_hides_sidebar_walks_findings_to_summary_and_back() {
    let mut app = inbox_of(1);
    let mut tx = Tx::default();
    reviewed(&mut app, &[None, None], 0);
    assert!(!app.in_detail_mode());
    // Enter moves into the findings walkthrough and hides the sidebar.
    app.run(Action::Open, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().cursor, 1);
    assert!(app.in_detail_mode());
    app.run(Action::Next, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().cursor, 2);
    app.run(Action::Next, &mut tx);
    assert!(app.pr.as_ref().unwrap().is_summary());
    app.run(Action::Previous, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().cursor, 2);
    // Esc returns to the 50/50 Overview with the sidebar visible again.
    app.run(Action::Back, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().cursor, 0);
    assert!(!app.in_detail_mode());
}

#[test]
fn unread_only_filters_read_rows_but_keeps_active_reviews() {
    let mut app = inbox_of(2);
    app.inbox[0].unread = false;
    assert_eq!(app.shown_keys().len(), 2);
    app.run(Action::UnreadOnly, &mut Tx::default());
    assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 2)]);
    let ready = Review { unopened: true, ..review_of(1, "", &[]) };
    app.hear(Event::Pr(Dossier { key: PrKey::new("o/r", 1), reviews: vec![ready], ..Dossier::default() }));
    assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 1), PrKey::new("o/r", 2)]);
}

#[test]
fn shift_arrows_jump_to_next_and_previous_unread_pr_wrapping_around() {
    let mut app = inbox_of(4);
    // PRs 1 and 3 in Review requests (1 unread, 3 read), PRs 2 and 4 in Conversations (2 read, 4 unread)
    app.inbox[1].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
    app.inbox[3].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
    app.inbox[1].unread = false;
    app.inbox[2].unread = false;
    // Order: [#1 (unread), #3 (read), #4 (unread), #2 (read)]
    let mut tx = Tx::default();
    app.show(PrKey::new("o/r", 3));
    app.run(Action::NextUnread, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
    app.run(Action::NextUnread, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 1);
    app.run(Action::PreviousUnread, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
    // With no unread PRs left, stays put.
    app.run(Action::ReadAll, &mut tx);
    app.run(Action::NextUnread, &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
}

#[test]
fn the_overview_leaves_out_old_news_until_you_ask() {
    for (messages, shown, left_out) in [(1, 1, 0), (4, 4, 0), (5, 3, 2), (9, 3, 6)] {
        let mut app = inbox_of(1);
        app.inbox[0].signals = vec![serde_json::from_str(r#"{"kind":"reply"}"#).unwrap(); messages];
        let signals = |app: &App| choices::of(app).iter().filter(|choice| matches!(choice, Choice::Signal(_))).count();
        assert_eq!((signals(&app), choices::hidden_news(&app)), (shown, left_out), "{messages} messages");
        if left_out > 0 {
            app.choose(Choice::AllNews, &mut Tx::default());
            assert_eq!(signals(&app), messages);
        }
    }
}

#[test]
fn the_file_you_see_first_counts_as_seen() {
    let mut app = inbox_of(1);
    let open = app.pr.as_mut().unwrap();
    open.show_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(open.seen.iter().copied().collect::<Vec<_>>(), [0]);
}

#[test]
fn flagging_is_the_main_action_once_a_line_is_chosen() {
    let mut app = inbox_of(1);
    app.tab = Tab::Changes;
    app.pr.as_mut().unwrap().show_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n");
    let main = |app: &App| keys::active(app).into_iter().find(|binding| binding.place == keys::Place::Main).map(|binding| binding.action);
    assert_eq!(main(&app), None);
    app.run(Action::Next, &mut Tx::default());
    assert_eq!(main(&app), Some(Action::Flag));
}

#[test]
fn the_changes_show_one_key_wherever_the_keys_are() {
    let mut app = inbox_of(1);
    for tab in [Tab::Findings, Tab::Changes] {
        app.tab = tab;
        let binding = keys::active(&app).into_iter().find(|binding| binding.action == Action::View(Tab::Changes)).unwrap();
        assert_eq!(binding.keys, ["2", "d"], "tab {tab:?}");
    }
}

#[test]
fn news_you_waited_for_is_read_only_on_the_pr_you_are_in() {
    for (tab, loading, unread) in [(Tab::Changes, Loading::Busy, 0), (Tab::Changes, Loading::Ready, 1), (Tab::Findings, Loading::Busy, 1)] {
        let mut app = inbox_of(1);
        let news = app.inbox.clone();
        (app.tab, app.inbox_loading) = (tab, loading);
        app.take_update(Update { rows: Some(news), reloaded: true, ..Update::default() });
        assert_eq!(state(&app).2.len(), unread, "tab {tab:?}");
    }
}

#[test]
fn only_an_empty_comment_is_left_behind() {
    for (text, shown) in [("", 2), ("wrong", 1)] {
        let mut app = inbox_of(2);
        app.pr.as_mut().unwrap().draft = Some(Draft { target: Target::Shot(0), edit: TextEdit::new(text), saving: false });
        app.open(PrKey::new("o/r", 2));
        assert_eq!(state(&app).0, shown, "{text}");
    }
}

#[test]
fn keep_and_skip_stay_on_the_finding_and_can_be_taken_back() {
    let mut app = inbox_of(1);
    reviewed(&mut app, &[None, None], 0);
    for (row, decision, decided) in [
        (1, Decision::Keep, [Some(Decision::Keep), None]),
        (2, Decision::Skip, [Some(Decision::Keep), Some(Decision::Skip)]),
        (1, Decision::Keep, [None, Some(Decision::Skip)]),
        (2, Decision::Keep, [None, Some(Decision::Keep)]),
    ] {
        app.read(row);
        app.run(Action::Decide(decision), &mut Tx::default());
        let open = app.pr.as_ref().unwrap();
        assert_eq!((open.cursor, open.findings().findings.iter().map(|f| f.decision).collect::<Vec<_>>()), (row, decided.to_vec()));
    }
}

#[test]
fn no_screen_gives_a_key_two_meanings() {
    let mut app = inbox_of(1);
    let check = |app: &App, screen: &str| {
        let mut seen = BTreeSet::new();
        for key in keys::active(app).iter().flat_map(|binding| binding.keys) {
            assert!(seen.insert(*key), "{key} has two meanings in {screen}");
        }
        assert!(seen.contains("?") && seen.contains("esc") == app.in_detail_mode(), "{screen}");
    };
    check(&app, "the inbox");
    for decision in [None, Some(Decision::Keep), Some(Decision::Posted)] {
        reviewed(&mut app, &[decision], 1);
        for tab in Tab::ALL {
            for row in [0, 1, 2] {
                app.read(row);
                app.go_to(tab);
                app.pr.as_mut().unwrap().diff_loading = Loading::Ready;
                check(&app, &format!("{tab:?}, row {row}, {decision:?}"));
            }
        }
    }
}

#[test]
fn the_inbox_says_what_is_left_of_a_review() {
    for (total, undecided, kept, note) in [
        (0, 0, 0, "Nothing found"),
        (1, 1, 0, "1 finding"),
        (5, 5, 0, "5 findings"),
        (5, 2, 1, "2 of 5 left"),
        (5, 0, 2, "2 to post"),
        (5, 0, 0, "Done"),
    ] {
        assert_eq!(tally_note(Tally { total, undecided, kept }), note);
    }
}

#[test]
fn post_summary_stays_one_clean_line() {
    let key = PrKey::new("o/unity", 15543);
    let posted = Posted { submitted: true, unsaved: None, retry: None, message: "8 comment(s) added\npath/a.ts 1\npath/b.ts 2".into(), posted: vec![0, 1], skipped: vec![2] };
    assert_eq!(post_summary(&key, Submission::Comment, &posted), "Posted 2 comments to unity #15543. (1 already on GitHub)");
    assert_eq!(post_summary(&key, Submission::Pending, &Posted { posted: vec![0], ..Default::default() }), "Added 1 comment to your pending review on unity #15543.");
    assert_eq!(post_summary(&key, Submission::Approve, &Posted::default()), "Approved unity #15543.");
}

fn capture(app: &mut App, screens: usize) {
    let shots = (1..=screens).map(|i| Shot { id: i.to_string(), state: i.to_string(), ..Shot::default() }).collect();
    let run = Some(Run { source: Source::LocalRun, at: None, headline: String::new(), shots });
    let key = app.chosen().unwrap();
    let mut dossier = app.prs.get(&key).cloned().unwrap_or(Dossier { key, ..Dossier::default() });
    dossier.screens.run = run;
    app.hear(Event::Pr(dossier));
}

/// The tab, the row of the findings and the screen.
fn place(app: &App) -> (Tab, usize, usize) {
    let open = app.pr.as_ref().unwrap();
    (app.tab, open.cursor, open.shot)
}

#[test]
fn a_review_is_one_walk_through_findings_screens_and_summary() {
    use Action::*;
    let mut app = inbox_of(1);
    reviewed(&mut app, &[None], 2);
    for (action, at) in [
        (View(Tab::Findings), (Tab::Findings, 1, 0)),
        (Next, (Tab::Screens, 0, 0)),
        (Next, (Tab::Screens, 0, 1)),
        (Next, (Tab::Findings, 2, 1)),
        (Previous, (Tab::Screens, 0, 1)),
        (Previous, (Tab::Screens, 0, 0)),
        (Previous, (Tab::Findings, 1, 0)),
        // Deciding and looking stay where they are.
        (Decide(Decision::Skip), (Tab::Findings, 1, 0)),
        (Next, (Tab::Screens, 0, 0)),
        (Look, (Tab::Screens, 0, 0)),
        (Next, (Tab::Screens, 0, 1)),
        (Look, (Tab::Screens, 0, 1)),
        (Next, (Tab::Findings, 2, 1)),
        (Undo, (Tab::Findings, 1, 1)),
        (Decide(Decision::Skip), (Tab::Findings, 1, 1)),
        (Last, (Tab::Findings, 2, 1)),
        (Previous, (Tab::Screens, 0, 1)),
        (Look, (Tab::Screens, 0, 1)),
        (First, (Tab::Screens, 0, 0)),
        (Last, (Tab::Screens, 0, 1)),
        (Next, (Tab::Findings, 2, 1)),
        (Next, (Tab::Findings, 2, 1)),
        (First, (Tab::Findings, 1, 1)),
        (Previous, (Tab::Findings, 1, 1)),
        (Last, (Tab::Findings, 2, 1)),
        (Back, (Tab::Findings, 0, 1)),
    ] {
        app.run(action, &mut Tx::default());
        assert_eq!(place(&app), at, "after {action:?}");
    }
    app.choose(Choice::Findings, &mut Tx::default());
    assert_eq!(place(&app), (Tab::Screens, 0, 1));
}

#[test]
fn the_inbox_counts_each_decision_at_once() {
    let mut app = inbox_of(1);
    reviewed(&mut app, &[None, None], 0);
    let key = app.chosen().unwrap();
    app.read(1);
    let mut seen = Vec::new();
    for action in [Action::Decide(Decision::Skip), Action::Next, Action::Decide(Decision::Skip), Action::Undo] {
        app.run(action, &mut Tx::default());
        seen.push(app.left(&key).unwrap().0.undecided);
    }
    assert_eq!(seen, [1, 1, 0, 1]);
}

#[test]
fn a_screen_flips_in_place_and_the_next_one_shows_how_it_is_now() {
    let mut app = inbox_of(1);
    capture(&mut app, 2);
    app.go_to(Tab::Screens);
    for (action, compare, before) in [
        (Action::Flip, Compare::Flip, true),
        (Action::Flip, Compare::Flip, false),
        (Action::Flip, Compare::Flip, true),
        (Action::Next, Compare::Flip, false),
        (Action::Compare, Compare::Both, false),
        (Action::Flip, Compare::Flip, true),
    ] {
        app.run(action, &mut Tx::default());
        assert_eq!((app.compare, app.pr.as_ref().unwrap().shows_before()), (compare, before), "after {action:?}");
    }
}

#[test]
fn flagging_a_screen_counts_as_looking_at_it() {
    let mut app = inbox_of(1);
    reviewed(&mut app, &[], 2);
    app.go_to(Tab::Screens);
    app.run(Action::Flag, &mut Tx::default());
    app.pr.as_mut().unwrap().draft.as_mut().unwrap().edit = TextEdit::new("Too tight");
    app.sent();
    app.save_draft();
    let Some(Command::Flag { finding, .. }) = app.sent().pop() else { panic!("the server hears of the flag") };
    let mut saved = app.pr.as_ref().unwrap().review.clone().unwrap();
    saved.findings.findings.push(*finding);
    app.flagged(Ok(saved));
    let open = app.pr.as_ref().unwrap();
    assert_eq!((open.unlooked(), place(&app).2, open.findings().findings[0].comment.as_str()), (1, 0, "Too tight"));
}

#[test]
fn a_review_captures_the_screens_its_pr_changes() {
    let diff = |path: &str| format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-a\n+b\n");
    for (path, skill, captured, only_code, captures) in [
        ("a.tsx", true, false, false, true),
        ("a.rs", true, false, false, false),
        ("a.tsx", false, false, false, false),
        ("a.tsx", true, true, false, false),
        ("a.tsx", true, false, true, false),
    ] {
        let mut app = inbox_of(2);
        let open = app.pr.as_mut().unwrap();
        open.can_run_visual = skill;
        open.show_diff(&diff(path));
        if captured { capture(&mut app, 1); }
        let key = app.chosen().unwrap();
        if only_code { app.review_code(0) } else { app.start_review(0, String::new()) }
        assert_eq!((app.is_running(&key), app.capturing(&key)), (true, captures), "{path} {skill} {captured} {only_code}");
    }
}

#[test]
fn a_stuck_visual_review_shows_everywhere_and_its_news_leads_to_it() {
    let key = PrKey::new("o/r", 2);
    for (said, asks) in [("Stop it?", true), ("You cancelled it. Reply to go on from here, or start over.", false)] {
        let mut app = inbox_of(2);
        app.take_captures(BTreeMap::from([(key.clone(), Status::Waiting(said.into()))]));
        let note = app.groups()[0].1[1].review_note.clone();
        assert_eq!(note.as_deref(), asks.then_some("Needs you"));
        app.open_news(key.clone());
        assert_eq!(app.tab, if asks { Tab::Screens } else { Tab::Findings });
        assert_eq!(choices::chosen(&app) == Some(Choice::Answer), asks);
    }
}

#[test]
fn approving_is_only_suggested_when_the_review_is_finished() {
    use Submission::*;
    for (decisions, screens, looked, mine, suggested) in [
        (&[Some(Decision::Skip)][..], 1, 1, false, Some(Approve)),
        (&[], 0, 0, false, Some(Approve)),
        (&[None], 0, 0, false, None),
        (&[Some(Decision::Skip)], 2, 1, false, Some(Approve)),
        (&[None], 2, 0, false, None),
        (&[Some(Decision::Keep), None], 0, 0, false, Some(Comment)),
        (&[], 0, 0, true, Some(Comment)),
    ] {
        let mut app = inbox_of(1);
        app.inbox[0].mine = mine;
        reviewed(&mut app, decisions, screens);
        app.pr.as_mut().unwrap().looked = (1..=looked).map(|i| i.to_string()).collect();
        app.ask_to_post();
        assert_eq!(app.posting.as_ref().unwrap().submission, suggested, "{decisions:?} {looked} of {screens} {mine}");
        let ways: Vec<Submission> = keys::submissions(&app).into_iter().map(|(_, submission)| submission).collect();
        assert_eq!(ways, if mine { vec![Comment] } else { vec![Comment, Approve, RequestChanges] });
    }
}

#[test]
fn the_summary_posts_only_what_you_kept_whatever_is_left() {
    for (decisions, picks) in [
        (&[None, None][..], &[][..]),
        (&[None, Some(Decision::Keep)], &[1]),
        (&[Some(Decision::Skip), None], &[]),
        (&[Some(Decision::Skip), Some(Decision::Keep)], &[1]),
    ] {
        let mut app = inbox_of(1);
        reviewed(&mut app, decisions, 2);
        app.read(decisions.len() + 1);
        app.run(Action::Open, &mut Tx::default());
        assert_eq!((app.posting.is_some(), app.pr.as_ref().unwrap().picks().as_slice()), (true, picks), "{decisions:?}");
    }
}

#[test]
fn a_pr_can_be_submitted_and_reviewed_from_everywhere() {
    for tab in Tab::ALL {
        let mut app = inbox_of(1);
        app.tab = tab;
        assert!(keys::active(&app).iter().any(|binding| binding.action == Action::Post && binding.keys == ["p"]), "{tab:?}");
        app.run(Action::Post, &mut Tx::default());
        assert_eq!(app.posting.as_ref().unwrap().submission, None);
        app.back();
        app.run(Action::View(tab), &mut Tx::default());
        assert!(keys::active(&app).iter().any(|binding| binding.action == Action::Reviews && binding.keys == ["r"]), "{tab:?}");
    }
}

#[test]
fn flags_after_submitting_can_follow() {
    for (flag, decision, can_post) in [(None, None, false), (Some("1"), Some(Decision::Keep), true), (Some("1"), Some(Decision::Posted), false)] {
        let mut app = inbox_of(1);
        reviewed(&mut app, &[decision], 0);
        app.change_review(|review| {
            review.submitted = Some("Approved · abc".into());
            review.findings.findings[0].flag = flag.map(String::from);
        });
        app.ask_to_post();
        assert_eq!(app.posting.is_some(), can_post, "{flag:?} {decision:?}");
    }
}

#[test]
fn the_inbox_keeps_still_until_it_refreshes() {
    for unread_only in [false, true] {
        let mut app = inbox_of(4);
        let mut tx = Tx::default();
        if unread_only { app.run(Action::UnreadOnly, &mut tx); }
        let order = |app: &App| app.shown_keys().into_iter().map(|key| key.number).collect::<Vec<_>>();
        app.open(PrKey::new("o/r", 1));
        assert_eq!(order(&app), [1, 2, 3, 4]);
        app.run(Action::Next, &mut tx);
        assert_eq!(state(&app).0, 2);
        let rows = app.inbox.clone();
        app.take_update(Update { rows: Some(rows.clone()), ..Update::default() });
        assert_eq!(order(&app), [1, 2, 3, 4]);
        app.open(PrKey::new("o/r", 2));
        let rows = app.inbox.clone();
        app.take_update(Update { rows: Some(rows), reloaded: true, ..Update::default() });
        // The open PR keeps its place.
        assert_eq!(order(&app), if unread_only { vec![2, 3, 4] } else { vec![2, 3, 4, 1] });
    }
}

#[test]
fn marking_everything_read_can_be_taken_back() {
    for (undone, unread, sent) in [(true, vec![1, 2], 0), (false, vec![], 1)] {
        let mut app = inbox_of(2);
        app.sent();
        let before = app.inbox.clone();
        app.run(Action::ReadAll, &mut Tx::default());
        // News of another mark does not bring them back.
        app.take_update(Update { rows: Some(before), ..Update::default() });
        assert!(state(&app).2.is_empty() && app.sent().is_empty());
        if undone { app.run(Action::UnreadAll, &mut Tx::default()); }
        app.send_read_all();
        assert_eq!((state(&app).2, app.sent().len(), app.can_unread_all()), (unread, sent, false));
    }
}

#[test]
fn a_review_that_finished_is_ready_until_it_is_opened() {
    let key = PrKey::new("o/r", 2);
    let mut app = inbox_of(2);
    app.notifications_off = true;
    let ready = Review { unopened: true, ..review_of(2, "", &[None]) };
    app.hear(Event::Pr(Dossier { key: key.clone(), reviews: vec![ready], ..Dossier::default() }));
    app.hear(Event::Alert { key: key.clone(), text: "Your review is ready".into() });
    assert_eq!(app.notice.take().unwrap().text, "Your review is ready: t");
    assert_eq!(app.groups()[0].0, Group::Ready);
    app.sent();
    app.open(key.clone());
    assert_eq!(app.groups()[0].0, Group::ToReview);
    assert!(app.sent().contains(&Command::Opened(key)));
}

#[test]
fn a_new_review_shows_at_once_unless_you_are_busy() {
    for (tab, shown) in [(Tab::Findings, 1), (Tab::Changes, 0)] {
        let mut app = inbox_of(1);
        app.go_to(tab);
        app.hear(Event::Pr(Dossier { key: app.chosen().unwrap(), reviews: vec![review_of(1, "", &[None])], ..Dossier::default() }));
        assert_eq!(app.pr.as_ref().unwrap().findings().findings.len(), shown, "{tab:?}");
    }
}

#[test]
fn looked_at_screens_are_remembered_until_they_are_captured_again() {
    let mut app = inbox_of(1);
    capture(&mut app, 2);
    app.pr.as_mut().unwrap().looked.insert("gone".into());
    app.go_to(Tab::Screens);
    app.sent();
    app.look();
    assert_eq!(app.sent(), [Command::Looked { key: PrKey::new("o/r", 1), screens: BTreeSet::from(["1".to_owned()]) }]);
}

#[test]
fn an_answer_shows_as_it_is_written_and_can_be_stopped() {
    let mut app = inbox_of(1);
    let key = app.chosen().unwrap();
    app.run(Action::Chat, &mut Tx::default());
    app.chat_mut().unwrap().input.text = "Why?".into();
    app.send();
    let turn = |answer: &str, done| crate::chat::Turn { id: "msg_1".into(), question: "Why?".into(), answer: answer.into(), error: None, done };
    let keys = |app: &App| keys::active(app).into_iter().map(|binding| binding.action).filter(|action| matches!(action, Action::Send | Action::StopAnswer | Action::NewChat)).collect::<Vec<_>>();
    for (event, answer, offered) in [
        (Event::Chat { key: key.clone(), turns: vec![turn("", false)] }, "", vec![Action::StopAnswer]),
        (Event::Answer { key: key.clone(), text: "Beca".into() }, "Beca", vec![Action::StopAnswer]),
        (Event::Chat { key: key.clone(), turns: vec![turn("Because.", true)] }, "Because.", vec![Action::Send, Action::NewChat]),
        // It belongs to a turn that is over.
        (Event::Answer { key: key.clone(), text: "Beca".into() }, "Because.", vec![Action::Send, Action::NewChat]),
    ] {
        app.hear(event);
        assert_eq!((app.chat().unwrap().turns[0].answer.as_str(), keys(&app)), (answer, offered));
    }
}

#[test]
fn hiding_a_pr_sorts_it_to_bottom_marks_it_read_and_advances_selection() {
    let mut app = inbox_of(3);
    app.inbox[2].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
    // Order: Review requests [#1, #2], Conversations [#3]. Selected: #1.
    let mut tx = Tx::default();
    app.run(Action::Hide(true), &mut tx);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 2);
    assert!(app.inbox[0].hidden && !app.inbox[0].unread);
    let groups: Vec<(Group, Vec<u64>)> = app.groups().into_iter().map(|(g, items)| (g, items.into_iter().map(|i| i.key.number).collect())).collect();
    assert_eq!(groups, vec![(Group::ToReview, vec![2]), (Group::Conversation, vec![3]), (Group::Hidden, vec![1])]);

    // Hiding a non-selected PR leaves selection untouched.
    app.set_hidden(&PrKey::new("o/r", 3), true);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 2);

    // Unread-only excludes hidden PRs.
    app.run(Action::UnreadOnly, &mut tx);
    assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 2)]);
    app.run(Action::UnreadOnly, &mut tx);

    // Unhiding restores the PR to its original section.
    app.show(PrKey::new("o/r", 1));
    app.run(Action::Hide(false), &mut tx);
    assert!(!app.inbox[0].hidden);
    assert_eq!(app.pr.as_ref().unwrap().key.number, 1);
    let groups: Vec<(Group, Vec<u64>)> = app.groups().into_iter().map(|(g, items)| (g, items.into_iter().map(|i| i.key.number).collect())).collect();
    assert_eq!(groups, vec![(Group::ToReview, vec![2, 1]), (Group::Hidden, vec![3])]);
}

#[test]
fn settings_take_the_keys_and_return_to_the_same_pr_and_tab() {
    for tab in [Tab::Findings, Tab::Changes, Tab::Screens] {
        let mut app = inbox_of(1);
        app.go_to(tab);
        let before = app.chosen();
        let action = |app: &App, key: &str| keys::active(app).into_iter().find(|b| b.keys.contains(&key)).map(|b| b.action);
        assert_eq!(action(&app, "⌘ ,"), Some(Action::Settings));
        app.run(Action::Settings, &mut Tx::default());
        assert!(app.in_settings);
        assert_eq!(action(&app, "space"), Some(Action::ToggleReviews));
        assert_eq!(action(&app, "w"), Some(Action::ToggleWebKit));
        app.run(Action::ToggleWebKit, &mut Tx::default());
        let settings = app.settings.as_ref().unwrap();
        assert!(!settings.webkit_visual_reviews && settings.optimized_reviews);
        assert_eq!(action(&app, "r"), None);
        assert_eq!(action(&app, "esc"), Some(Action::Settings));
        app.run(Action::Settings, &mut Tx::default());
        assert!(!app.in_settings);
        assert_eq!(app.chosen(), before);
        assert_eq!(app.tab, tab);
    }
}
