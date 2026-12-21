//! The 50% inbox pane: single-line tabular rows matching the terminal inbox's scannable layout.
use chrono::Utc;
use rune::{Align, El, TextStyle, Tx, col, el, row, text};
use rune_kit::{Kit, Spinner};

use super::{BAR, TRAFFIC_LIGHTS, act_here, check, chosen_fill, icons, key_cap, label, scroller, search_box};
use crate::app::{App, Group, Item, Loading, row_key};
use crate::inbox::{SignalTone, age};
use crate::keys::Action;
use crate::words::{self, count};

pub fn view(app: &App, k: &Kit) -> El {
    let chosen = app.chosen();
    let groups = app.shown_groups();
    let unread = app.inbox.iter().filter(|row| row.unread).count();
    let mut head = row()
        .w_full()
        .h(BAR)
        .pl(TRAFFIC_LIGHTS)
        .pr(16.0)
        .gap(8.0)
        .center_y()
        .window_drag()
        .child(text("Inbox").font(k.ty.ui_medium).color(k.c.text_base))
        .child(el().grow(1.0));
    if unread > 0 || app.unread_only {
        head = head.child(unread_toggle(unread, app.unread_only, k));
    }
    if app.inbox_loading == Loading::Busy {
        head = head.child(Spinner::new().size(12.0).build(k));
    }

    let mut list = col().w_full().px(10.0).pb(16.0);
    if let Loading::Failed(error) = &app.inbox_loading {
        let what = text("The inbox did not refresh").font(k.ty.small).color(k.c.danger.fg).grow(1.0).min_w(0.0).truncate();
        let why = text(words::title(error)).font(k.ty.small).color(k.c.text_faint).max_lines(2).wrap_anywhere().help_when_truncated(error.clone());
        let again = act_here(app, Action::Refresh, "Retry", k);
        list = list.child(col().key("inbox-error").w_full().pl(16.0).pt(8.0).child(row().w_full().center_y().child(what).children(again)).child(why.pr(8.0)));
    }
    if groups.is_empty() {
        list = list.child(empty_state(app, k));
    }
    for (group, items) in &groups {
        list = list.child(section_header(*group, items, k));
        list = list.children(items.iter().map(|item| pr_row(*group, item, chosen.as_ref() == Some(&item.key), app.hovered_row.as_ref() == Some(&item.key), k)));
    }
    let search = search_box(app, "Find a PR by title, number or author", k).filter(|_| !app.in_detail_mode());
    let search = search.map(|input| col().w_full().px(12.0).pb(6.0).child(input));
    col().key("inbox").h_full().min_h(0.0).child(head).children(search).child(scroller("inbox-list", k, list)).children(notifications_off(app, k))
}

fn unread_toggle(unread: usize, active: bool, k: &Kit) -> El {
    let text_color = if active { k.c.info.fg } else { k.c.text_muted };
    let label = if unread > 0 { format!("Unread {}", count(unread)) } else { "Unread".into() };
    let dot = el().size(6.0, 6.0).radius(3.0).fill(if active || unread > 0 { k.c.info.icon } else { k.c.border_strong });
    let pill = row()
        .key("unread-toggle")
        .role("button")
        .label(if active { "Show all PRs" } else { "Show unread PRs only" })
        .h(28.0)
        .pl(8.0)
        .pr(4.0)
        .gap(6.0)
        .center_y()
        .radius(k.radius.md)
        .press_scale(0.97)
        .no_window_drag()
        .child(dot)
        .child(text(label).font(k.ty.small_medium.features("'tnum' 1")).color(text_color))
        .child(key_cap("u", k))
        .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::UnreadOnly, tx));
    if active {
        pill.fill(k.c.info.icon.alpha(0.14)).border(1.0, k.c.info.icon.alpha(0.35))
    } else {
        pill.hover_fill(k.c.hover).border(1.0, k.c.border_muted)
    }
}

fn section_header(group: Group, items: &[Item], k: &Kit) -> El {
    let unread = items.iter().filter(|item| item.unread).count();
    let heading_style = TextStyle { size: 11.0, line_height: 14.0, tracking: 0.6, ..k.ty.small_medium };
    let summary = if unread > 0 && !group.is_active_review() {
        text(format!("{} unread", count(unread))).font(k.ty.small.features("'tnum' 1")).color(k.c.info.fg)
    } else {
        text(count(items.len())).font(k.ty.small.features("'tnum' 1")).color(k.c.text_faint)
    };
    row()
        .key(format!("{group:?}"))
        .w_full()
        .pl(24.0)
        .pr(10.0)
        .pt(14.0)
        .pb(4.0)
        .center_y()
        .child(text(group.title().to_uppercase()).font(heading_style).color(k.c.text_faint).grow(1.0).min_w(0.0).truncate())
        .child(summary)
}

fn empty_state(app: &App, k: &Kit) -> El {
    if app.unread_only && !app.inbox.is_empty() && app.search.is_none() {
        let show_all = act_here(app, Action::UnreadOnly, "Show all", k);
        return col()
            .w_full()
            .px(24.0)
            .pt(16.0)
            .gap(6.0)
            .child(text("All caught up").font(k.ty.ui_medium).color(k.c.text_base))
            .child(text("No unread pull requests.").font(k.ty.small).color(k.c.text_faint))
            .children(show_all.map(|btn| row().ml(-8.0).pt(2.0).child(btn)));
    }
    let nothing = if app.search.is_some() { "No PR matches" } else { "Nothing needs you" };
    text(nothing).font(k.ty.ui).color(k.c.text_muted).px(24.0).pt(12.0)
}

fn notifications_off(app: &App, k: &Kit) -> Option<El> {
    let turn_on = app.notifications_off.then(|| act_here(app, Action::AllowNotifications, "Turn on", k))?;
    Some(row().w_full().pl(24.0).pr(10.0).py(8.0).center_y().child(label("Notifications are off", k).grow(1.0)).children(turn_on))
}

/// One crisp tabular line per PR: status dot, `#number`, `who · signal`, age, title, optional review badge, and quick hide/unhide button.
fn pr_row(group: Group, item: &Item, chosen: bool, hovered: bool, k: &Kit) -> El {
    let key = item.key.clone();
    let hover_key = item.key.clone();
    let active = item.unread || group.is_active_review();
    let glyph = match group {
        Group::Reviewing => row().size(12.0, 12.0).center().child(Spinner::new().size(11.0).build(k)),
        Group::Ready => row().size(12.0, 12.0).center().child(check(k.c.success.icon, k)),
        _ if item.unread => row().size(12.0, 12.0).center().child(el().size(6.0, 6.0).radius(3.0).fill(k.c.info.icon)),
        _ => el().size(12.0, 12.0),
    };

    let num_style = TextStyle { size: 12.0, line_height: 16.0, ..k.ty.mono };
    let number = text(format!("#{}", item.key.number))
        .font(num_style)
        .color(if chosen { k.c.text_muted } else { k.c.text_faint })
        .w(58.0)
        .truncate();

    let signal_color = if active {
        match item.tone {
            SignalTone::Danger => k.c.danger.fg,
            SignalTone::Warning => k.c.warning.fg,
            SignalTone::Success => k.c.success.fg,
            SignalTone::Normal => k.c.text_base,
        }
    } else if chosen {
        k.c.text_muted
    } else {
        k.c.text_faint
    };
    let signal = text(item.label.clone()).font(if active { k.ty.small_medium } else { k.ty.small }).color(signal_color).w(144.0).truncate();

    let age_str = item.at.map(|at| age(at, Utc::now())).unwrap_or_default();
    let age_el = text(age_str)
        .font(k.ty.small.features("'tnum' 1"))
        .color(if chosen { k.c.text_muted } else { k.c.text_faint })
        .w(30.0)
        .align(Align::End);

    let title_color = if active || chosen {
        k.c.text_base
    } else if item.hidden || item.covered || item.bot {
        k.c.text_faint
    } else {
        k.c.text_muted
    };
    let title_font = if active { k.ty.ui_medium } else { k.ty.ui };
    let title = text(item.title.clone()).font(title_font).color(title_color).truncate().grow(1.0).min_w(0.0);

    let badge = item.review_note.as_ref().map(|note| {
        let fg = if group == Group::Ready {
            k.c.success.fg
        } else if group == Group::Reviewing {
            k.c.text_muted
        } else {
            k.c.text_faint
        };
        row()
            .h(20.0)
            .px(6.0)
            .center_y()
            .radius(k.radius.sm)
            .fill(k.c.text_base.alpha(0.06))
            .child(text(note.clone()).font(k.ty.small).color(fg).truncate().max_w(104.0))
    });

    let hide_btn = (chosen || hovered).then(|| {
        let btn_key = item.key.clone();
        let hide = !item.hidden;
        let label_text = if hide { "Hide PR" } else { "Unhide PR" };
        let glyph = if hide { &icons::EYE_OFF } else { &icons::EYE };
        row()
            .key(format!("hide-{}", row_key(&item.key)))
            .role("button")
            .label(label_text)
            .help(if hide { "Move to Hidden (h)" } else { "Restore to inbox (h)" })
            .size(24.0, 24.0)
            .center()
            .radius(k.radius.sm)
            .hover_fill(k.c.text_base.alpha(0.08))
            .press_scale(0.95)
            .child(icons::draw(glyph, 14.0, k.c.text_muted))
            .on_press(move |app: &mut App, tx: &mut Tx| {
                tx.instant();
                app.set_hidden(&btn_key, hide);
            })
    });

    let line = row()
        .key(row_key(&item.key))
        .role("button")
        .label(format!("{} {}", item.key.short(), item.title))
        .w_full()
        .h(32.0)
        .pl(6.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.md)
        .child(glyph)
        .child(number)
        .child(signal)
        .child(age_el)
        .child(title)
        .children(badge)
        .children(hide_btn)
        .on_hover_change(move |app: &mut App, inside, tx: &mut Tx| {
            tx.instant();
            if inside {
                app.hovered_row = Some(hover_key.clone());
            } else if app.hovered_row.as_ref() == Some(&hover_key) {
                app.hovered_row = None;
            }
        })
        .on_press(move |app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.show(key.clone());
        })
        .on_double_press(|app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.run(Action::Open, tx);
        });
    chosen_fill(line, chosen, true, k)
}
