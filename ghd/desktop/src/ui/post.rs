use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, TextArea};

use super::{hint, key_cap, option};
use crate::app::{App, OpenPr, PostDialog};
use crate::ghd::Submission;
use crate::keys::Action;

pub fn view(open: &OpenPr, dialog: &PostDialog, k: &Kit, layer: &mut Vec<El>) {
    let picks = open.picks().len();
    let comments = if picks == 1 { "1 comment".to_owned() } else { format!("{picks} comments") };
    let (what, action) = match (dialog.submission, picks) {
        (Submission::Approve, 0) => ("Approves the pull request without inline comments.".to_owned(), "Approve".to_owned()),
        (Submission::Approve, _) => (format!("Posts {comments} and approves the pull request."), format!("Approve with {comments}")),
        (_, 0) => ("Approve at least one finding to post comments, or switch to Approve.".to_owned(), "Post".to_owned()),
        (_, _) => (format!("Posts {comments} as a review now, or save {} as pending on GitHub.", if picks == 1 { "it" } else { "them" }), format!("Post {comments}")),
    };
    let can_post = picks > 0 || dialog.submission == Submission::Approve;
    let choice = [("⌘ 1", Submission::Comment), ("⌘ 2", Submission::Approve)]
        .map(|(key, submission)| option(submission.label(), key, submission == dialog.submission, Action::Submission(submission), k));

    let message = TextArea::new(&dialog.message)
        .label("Message")
        .placeholder("Message (optional)")
        .width(None)
        .auto_grow(3, 8)
        .return_inserts_newline(true)
        .on_key_preview(App::key)
        .on_edit_opt(|app: &mut App| app.posting.as_mut().map(|dialog| &mut dialog.message))
        .build(k);

    let mut body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .child(row().ml(-8.0).gap(4.0).children(choice))
        .child(text(what).font(k.ty.ui).color(k.c.text_muted).wrap())
        .child(message);

    if let Some(error) = &dialog.error {
        body = body.child(text(error.clone()).key("error").font(k.ty.ui).color(k.c.danger.fg).wrap().selectable(true));
    }

    let cancel = hint("esc", "Cancel", k).key("cancel").on_press(|app: &mut App| app.posting = None);
    let pending = (picks > 0).then(|| {
        row()
            .gap(6.0)
            .center_y()
            .child(key_cap("⇧ ⌘ enter", k))
            .child(
                Button::new("Save pending")
                    .variant(ButtonVariant::Ghost)
                    .disabled(dialog.sending)
                    .on_press(App::post_pending)
                    .build(k)
                    .key("submit-pending"),
            )
    });
    let label = if dialog.sending { "Posting…".to_owned() } else { action };
    let submit = row()
        .gap(6.0)
        .center_y()
        .child(key_cap("⌘ enter", k))
        .child(
            Button::new(label)
                .variant(ButtonVariant::Contrast)
                .disabled(dialog.sending || !can_post)
                .on_press(App::post)
                .build(k)
                .key("submit"),
        );

    let footer = row().w_full().pt(4.0).gap(12.0).center_y().child(cancel).child(el().grow(1.0)).children(pending).child(submit);
    body = body.child(footer);

    Dialog::new("post-dialog", format!("Post review to {}", open.key.short()))
        .open(true)
        .width(560.0)
        .fit()
        .on_close(|app: &mut App| app.posting = None)
        .child(body)
        .build(k, layer);
}
