//! Notifications in macOS's Notification Center. Only the bundled app can post them.
use std::thread;
use std::time::Duration;

use rune::AppHandle;
use rune_notify::{Notification, Permission};

use crate::app::App;
use crate::store::PrKey;

const PR: &str = "pr";

/// Asks for permission, keeps track of it, and opens the PR of a notification that is clicked.
pub fn start(handle: AppHandle<App>) {
    if !rune_notify::available() {
        return;
    }
    let clicked = handle.clone();
    rune_notify::on_click(move |click| {
        if let Some(key) = click.get(PR).and_then(PrKey::parse) {
            clicked.update(move |app, _| app.open(key));
            rune_notify::bring_to_front();
        }
    });
    rune_notify::request_permission(|_| {});
    // macOS does not say when the setting changes.
    thread::spawn(move || {
        loop {
            let handle = handle.clone();
            rune_notify::permission(move |permission| {
                let off = permission == Permission::Denied;
                handle.update(move |app, _| app.notifications_off = off);
            });
            thread::sleep(Duration::from_secs(5));
        }
    });
}

/// Whether the notification was posted. While you look at the window, it is for the window to say.
pub fn post(key: &PrKey, text: &str, title: &str) -> bool {
    let id = key.id();
    rune_notify::available() && !rune_notify::app_focused() && rune_notify::post(&Notification::new(id.clone(), text).body(title).info(PR, id).sound(true))
}
