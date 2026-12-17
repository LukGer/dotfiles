//! Every key of the screen that is open.
use rune::{El, col, row, text};
use rune_kit::{Dialog, Kit};

use super::{key_cap, label};
use crate::app::App;
use crate::keys::{self, Action, Binding};

pub fn view(app: &App, k: &Kit, layer: &mut Vec<El>) {
    let here = keys::page(app).into_iter();
    let (moves, acts): (Vec<Binding>, Vec<Binding>) = here.partition(|binding| binding.action.is_move());
    let everywhere = keys::everywhere(app).into_iter().filter(|binding| binding.action != Action::Keys).collect();
    let mut left = col().grow(1.0).min_w(0.0).gap(20.0);
    if !acts.is_empty() {
        left = left.child(group("Do", acts, k));
    }
    let left = left.child(group("Anywhere", everywhere, k));
    let body = row().w_full().px(16.0).pb(20.0).gap(32.0).items_start().child(left).child(group("Move", moves, k).grow(1.0));
    Dialog::new("key-sheet", "Keys").open(true).width(720.0).fit().on_close(|app: &mut App| app.key_sheet = false).child(body).build(k, layer);
}

/// What each key does on the left, its keys on the right.
fn group(title: &'static str, bindings: Vec<Binding>, k: &Kit) -> El {
    let lines = bindings.into_iter().map(|binding| {
        let mut keys = row().gap(6.0).center_y();
        for (i, key) in binding.keys.iter().enumerate() {
            if i > 0 {
                keys = keys.child(text("or").font(k.ty.small).color(k.c.text_faint));
            }
            keys = keys.child(key_cap(key, k));
        }
        let what = if binding.action == Action::Back { format!("Back to {}", binding.label.to_lowercase()) } else { binding.label.into_owned() };
        row().w_full().h(28.0).gap(12.0).center_y().child(label(&what, k).grow(1.0)).child(keys)
    });
    let title = text(title).font(k.ty.small_medium).color(k.c.text_base).pb(4.0);
    col().min_w(0.0).child(title).children(lines)
}
