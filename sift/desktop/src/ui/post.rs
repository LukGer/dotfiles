use rune::{El, col, el, row, text};
use rune_kit::{Dialog, Kit, TextArea};

use super::{button_key_cap, hint, option};
use crate::app::{App, OpenPr, PostDialog};
use crate::commands::Submission;
use crate::keys::Action;

pub fn view(open: &OpenPr, dialog: &PostDialog, k: &Kit, layer: &mut Vec<El>) {
    let picks = open.picks().len();
    let comments = if picks == 1 { "1 comment".to_owned() } else { format!("{picks} comments") };
    let (what, action) = match (dialog.submission, picks) {
        (Submission::Approve, 0) => ("Approves the pull request without inline comments.".to_owned(), "Approve".to_owned()),
        (Submission::Approve, _) => (format!("Posts {comments} and approves the pull request."), format!("Approve · {picks}")),
        (_, 0) => ("Keep at least one finding to post comments, or switch to Approve.".to_owned(), "Post".to_owned()),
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
        .on_edit_opt(|app: &mut App| app.posting.as_mut().filter(|dialog| !dialog.sending).map(|dialog| &mut dialog.message))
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

    let left = open.findings.tally().undecided;
    if left > 0 {
        body = body.child(text(format!("{left} still undecided · These comments won’t be included.")).font(k.ty.ui).color(k.c.warning.fg));
    }
    if dialog.confirm_change {
        body = body.child(text("New commits arrived. Check the latest changes before submitting.").font(k.ty.ui_medium).color(k.c.danger.fg));
    }
    let cancel = if dialog.sending { el() } else { hint("esc", "Cancel", k).key("cancel").on_press(App::back) };
    let pending = (picks > 0).then(|| {
        let mut btn = row()
            .key("submit-pending")
            .role("button")
            .label("Save as pending review")
            .h(32.0)
            .pl(10.0)
            .pr(6.0)
            .gap(8.0)
            .center_y()
            .radius(k.radius.md)
            .border(1.0, k.c.border_base)
            .child(text("Pending").font(k.ty.ui_medium).color(if dialog.sending { k.c.text_faint } else { k.c.text_base }))
            .child(button_key_cap("⇧ ⌘ enter", false, k));
        if !dialog.sending {
            btn = btn.hover_fill(k.c.hover).press_scale(0.97).on_press(App::post_pending);
        }
        btn
    });

    let label = if dialog.sending { "Posting…".to_owned() } else if dialog.confirm_change { "Check new commit…".into() } else if dialog.error.is_some() { format!("Retry · {action}") } else { action };
    let enabled = !dialog.sending && can_post;
    let mut submit = row()
        .key("submit")
        .role("button")
        .label(label.clone())
        .h(32.0)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.md)
        .fill(if enabled { k.c.bg_contrast } else { k.c.bg_contrast.alpha(0.35) })
        .child(text(label).font(k.ty.ui_medium).color(k.c.text_contrast))
        .child(button_key_cap("⌘ enter", true, k));
    if enabled {
        submit = submit.press_scale(0.97).on_press(App::post);
    }

    let footer = row().w_full().pt(4.0).gap(8.0).center_y().child(cancel).child(el().grow(1.0)).children(pending).child(submit);
    body = body.child(footer);

    Dialog::new("post-dialog", format!("Post review to {}", open.key.short()))
        .open(true)
        .width(580.0)
        .fit()
        .on_close(|app: &mut App| { if app.posting.is_some() { app.back() } })
        .child(body)
        .build(k, layer);
}
