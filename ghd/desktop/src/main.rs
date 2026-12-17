//! ghd as a native window: the PR inbox, one finding at a time, and the changes and screens to flag.
#![forbid(unsafe_code)]
mod app;
mod choices;
#[cfg(debug_assertions)]
mod fixtures;
mod ghd;
mod inbox;
mod keys;
mod notify;
mod paths;
mod snippet;
mod store;
mod ui;
mod visual;
mod words;

use app::App;
use rune::{AppSpec, Chrome};

fn main() {
    paths::adopt_shell_path();
    let spec = AppSpec {
        min_size: Some((1100.0, 640.0)),
        setup: Some(|app: &mut App, waker| app.set_waker(waker)),
        poll: Some(App::poll),
        on_key: Some(App::key),
        fonts: ui::theme::FONTS,
        families: ui::theme::FAMILIES,
        ..AppSpec::new("Sift", (1440.0, 900.0), || App::new(None), ui::view)
    };
    let app = rune::App::new(spec);
    let handle = app.handle();
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 19.0)), drag_regions: true };
    app.init(move || App::new(Some(handle))).chrome(chrome).run();
}
