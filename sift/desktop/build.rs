//! Stamps when this version was built, so a window and a server can tell which of them is newer.
use std::time::SystemTime;

fn main() {
    for input in ["src", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={input}");
    }
    let built = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).expect("the clock is past 1970");
    println!("cargo:rustc-env=SIFT_BUILD={}", built.as_secs());
}
