//! Notifications in macOS's Notification Center. Only the bundled app can post them.
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rune_notify::{Notification, Permission};

use crate::pr::PrKey;

const PR: &str = "pr";

/// Asks for permission and keeps `off` told whether it is denied. `clicked` gets the PR of each
/// notification that is clicked.
pub fn start(clicked: impl Fn(PrKey) + Send + Sync + 'static, off: impl Fn(bool) + Send + Sync + 'static) {
    if !rune_notify::available() {
        return;
    }
    rune_notify::on_click(move |click| {
        if let Some(key) = click.get(PR).and_then(PrKey::parse) {
            clicked(key);
            rune_notify::bring_to_front();
        }
    });
    rune_notify::request_permission(|_| {});
    let off = Arc::new(off);
    // macOS does not say when the setting changes.
    thread::spawn(move || {
        loop {
            let off = off.clone();
            rune_notify::permission(move |permission| off(permission == Permission::Denied));
            thread::sleep(Duration::from_secs(5));
        }
    });
}

/// Whether the notification was posted. While you look at the window, it is for the window to say.
pub fn post(key: &PrKey, text: &str, title: &str) -> bool {
    let id = key.id();
    rune_notify::available() && !rune_notify::app_focused() && rune_notify::post(&Notification::new(id.clone(), text).body(title).info(PR, id).sound(true))
}
