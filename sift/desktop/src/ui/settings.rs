use rune::{El, Tx, col, el, row, text};
use rune_kit::{Kit, Switch};

use super::{BAR, TRAFFIC_LIGHTS, footer, heading, icons, page, pressable, rule, title_style};
use crate::app::{App, keys::Action};
use crate::settings::Settings;

pub fn view(app: &App, settings: Settings, k: &Kit) -> El {
    let back = pressable(k).key("settings-back").role("button").label("Back").no_window_drag()
        .child(icons::draw(&icons::ARROW_LEFT, 16.0, k.c.text_muted))
        .child(text("Back").font(k.ty.ui_medium).color(k.c.text_base))
        .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::Settings, tx));
    let bar = row().w_full().h(BAR).pl(TRAFFIC_LIGHTS).center_y().window_drag().child(back);
    let optimized = settings.optimized_reviews;
    let switch = Switch::new(optimized).label("Optimized reviews").hide_label().on_toggle(App::toggle_reviews).build(k).key("optimized-reviews");
    let description = if optimized {
        "Sift coordinates eligible reviews directly. An agent handles custom rules, follow-up reviews and cases that need more context."
    } else {
        "Classic mode uses an agent to plan every review, gather context and assemble findings."
    };
    let section = col().w_full().gap(12.0)
        .child(heading("Code reviews", k))
        .child(rule(k))
        .child(row().w_full().center_y().gap(12.0)
            .child(text("Optimized reviews").font(k.ty.body_medium).color(k.c.text_base))
            .child(el().grow(1.0))
            .child(text(if optimized { "On" } else { "Off" }).font(k.ty.ui).color(k.c.text_muted))
            .child(switch))
        .child(text(description).font(k.ty.ui).color(k.c.text_muted).wrap())
        .child(rule(k))
        .child(text("Changes apply to the next review. To compare workflows, switch modes and review the same commit again. Both results stay in review history.").font(k.ty.small).color(k.c.text_muted).wrap());
    let content = col().gap(32.0).child(text("Settings").font(title_style(k)).color(k.c.text_base)).child(section);
    let window = col().key("settings").w_full().h_full().fill(k.c.bg_base)
        .child(bar).child(rule(k)).child(page("settings-page", k, content).grow(1.0).min_h(0.0)).child(footer(app, k));
    rune_kit::root(window, Vec::new())
}
