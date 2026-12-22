//! The changes, one file at a time. Any line can be flagged.
use rune::{El, Tx, col, el, text};
use rune_kit::diff::{Annotation, DiffState, DiffView, Side};
use rune_kit::{Kit, Spinner};

use super::{WRONG, composer, message, panes, pressable, search_box, theme};
use crate::app::{App, DRAFT, Loading, OpenPr, Target};
use crate::words::count;

pub fn view(app: &App, open: &OpenPr, k: &Kit) -> El {
    match &open.diff_loading {
        Loading::Busy => col().w_full().center().child(Spinner::new().size(18.0).build(k)),
        Loading::Failed(error) => message(k, "The changes did not load", error),
        Loading::Ready => panes("files", files(app, open, k), code(app, k), k),
    }
}

fn files(app: &App, open: &OpenPr, k: &Kit) -> El {
    let all = open.diff.files();
    let seen = text(format!("{} of {} files seen", count(open.seen.len()), count(all.len()))).font(k.ty.small).color(k.c.text_faint).px(8.0).pt(4.0).pb(8.0);
    let mut list = col().w_full().child(seen).children(search_box(app, "Find a file", k).map(|input| input.mb(8.0)));
    let shown = app.shown_files();
    if shown.is_empty() {
        list = list.child(text("No file matches").font(k.ty.ui).color(k.c.text_muted).px(8.0));
    }
    for i in shown {
        let file = &all[i];
        let path = file.path();
        let found = open.findings.findings.iter().filter(|finding| finding.file == path).count();
        let chosen = open.file == i;
        let color = if chosen || !open.seen.contains(&i) { k.c.text_base } else { k.c.text_faint };
        let mut line = pressable(k)
            .key(format!("file-{i}"))
            .role("button")
            .label(path.to_owned())
            .w_full()
            .child(text(open.file_names[i].clone()).font(k.ty.ui).color(color).truncate_middle().help_when_truncated(path).grow(1.0).min_w(0.0))
            .on_press(move |app: &mut App| {
                if let Some(open) = &mut app.pr {
                    open.show_file(i);
                }
            });
        if found > 0 {
            line = line.child(text(found.to_string()).font(k.ty.small_medium).color(k.c.warning.fg));
        }
        list = list.child(if chosen { line.fill(k.c.pressed) } else { line });
    }
    list
}

fn code(app: &App, k: &Kit) -> El {
    let kit = k.clone();
    let diff = DiffView::new(diff_of, diff_of_mut)
        .look(theme::diff(k))
        .comment_filter(|_, at| at.side == Side::New)
        .on_comment(|app: &mut App, lines, tx: &mut Tx| app.write(Target::Lines(lines), tx))
        .annotation(move |app: &App, at: &Annotation| note(app, &at.id, &kit))
        .build(app, k);
    col().key("code").child(diff)
}

/// Under a line: the flag being written, or a finding's title that leads to it.
fn note(app: &App, id: &str, k: &Kit) -> El {
    let Some(open) = &app.pr else { return el() };
    let frame = col().w_full().max_w(720.0).px(16.0).py(6.0);
    if id == DRAFT {
        return open.draft.as_ref().map_or_else(el, |draft| frame.child(composer(draft, "Flag these lines", WRONG, "Flag", k)));
    }
    let found = id.parse::<usize>().ok().and_then(|row| Some((row, open.findings.findings.get(open.finding_at(row)?)?)));
    let Some((row, finding)) = found else { return el() };
    let title = pressable(k)
        .key(format!("note-{row}"))
        .shrink()
        .min_w(0.0)
        .role("button")
        .label(finding.title.clone())
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .child(text(finding.title.clone()).font(k.ty.ui).color(k.c.text_base).truncate().min_w(0.0))
        .on_press(move |app: &mut App| app.read(row));
    frame.child(rune::row().w_full().child(title))
}

/// `DiffView` borrows its state from the app, and is only built while a PR is open.
fn diff_of(app: &App) -> &DiffState {
    &app.pr.as_ref().expect("the changes need an open PR").diff
}

fn diff_of_mut(app: &mut App) -> &mut DiffState {
    &mut app.pr.as_mut().expect("the changes need an open PR").diff
}
