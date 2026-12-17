use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, TextArea};

use super::{hint, key_cap, option};
use crate::app::{App, OpenPr, PostDialog};
use crate::ghd::Submission;
use crate::keys::Action;

pub fn view(open: &OpenPr, dialog: &PostDialog, k: &Kit, layer: &mut Vec<El>) {
    let picks = open.picks().len();
    let comments = if picks == 1 { "1 comment".to_owned() } else { format!("{picks} comments") };
    let (what, action) = match (dialog.submission, picks) {
        (Submission::Pending, _) => (format!("Adds {comments} to your pending review. Nobody sees them until you submit it on GitHub."), format!("Add {comments}")),
        (Submission::Comment, _) => (format!("Posts {comments} now, as a review without a verdict."), format!("Post {comments}")),
        (Submission::Approve, 0) => ("Approves the pull request without comments.".to_owned(), "Approve".to_owned()),
        (Submission::Approve, _) => (format!("Posts {comments} and approves the pull request."), format!("Approve with {comments}")),
    };
    let possible = picks > 0 || dialog.submission == Submission::Approve;
    let choice = [("⌘ 1", Submission::Pending), ("⌘ 2", Submission::Comment), ("⌘ 3", Submission::Approve)]
        .map(|(key, submission)| option(submission.label(), key, submission == dialog.submission, Action::Submission(submission), k));
    let mut body = col().w_full().px(16.0).pb(16.0).gap(14.0).child(row().ml(-8.0).gap(4.0).children(choice));
    let what = if possible { what } else { "Keep at least one finding to post it.".to_owned() };
    body = body.child(text(what).font(k.ty.ui).color(k.c.text_muted).wrap());
    if dialog.submission != Submission::Pending {
        let message = TextArea::new(&dialog.message)
            .label("Message")
            .placeholder("Message (optional)")
            .width(None)
            .auto_grow(3, 8)
            .return_inserts_newline(true)
            .on_key_preview(App::key)
            .on_edit_opt(|app: &mut App| app.posting.as_mut().map(|dialog| &mut dialog.message))
            .build(k);
        body = body.child(message);
    }
    if let Some(error) = &dialog.error {
        body = body.child(text(error.clone()).key("error").font(k.ty.ui).color(k.c.danger.fg).wrap().selectable(true));
    }
    let cancel = hint("esc", "Cancel", k).key("cancel").on_press(|app: &mut App| app.posting = None);
    let label = if dialog.sending { "Posting…".to_owned() } else { action };
    let submit = Button::new(label)
        .variant(ButtonVariant::Contrast)
        .disabled(dialog.sending || !possible)
        .on_press(App::post)
        .build(k)
        .key("submit");
    body = body.child(row().w_full().pt(4.0).gap(8.0).center_y().justify_end().child(cancel).child(key_cap("⌘ enter", k)).child(submit));
    Dialog::new("post-dialog", format!("Post to {}", open.key.short()))
        .open(true)
        .width(440.0)
        .fit()
        .on_close(|app: &mut App| app.posting = None)
        .child(body)
        .build(k, layer);
}
