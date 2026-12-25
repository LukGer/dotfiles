//! Sift as a native window: the PR inbox, one finding at a time, and the changes and screens to flag.
#![forbid(unsafe_code)]
mod app;
mod chat;
mod check;
mod client;
mod db;
#[cfg(debug_assertions)]
mod fixtures;
mod git;
mod github;
mod inbox;
mod models;
mod notify;
mod opencode;
mod packet;
mod paths;
mod post;
mod pr;
mod process;
mod protocol;
mod review;
mod save;
mod server;
mod settings;
mod snippet;
mod store;
mod ui;
mod verify;
mod visual;
mod visual_run;
mod words;

use app::App;
use rune::{AppSpec, Chrome};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => std::process::exit(check::main(&args[1..])),
        Some("serve") => std::process::exit(server::main()),
        Some("save") => std::process::exit(save::main(&args[1..])),
        Some("visual") => std::process::exit(visual_run::main(&args[1..])),
        Some("review") => std::process::exit(review::main(&args[1..])),
        _ => {}
    }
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
