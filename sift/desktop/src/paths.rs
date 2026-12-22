//! Where Sift keeps its files. The app reads the same ones as the `sift` commands.
use std::env;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_default())
}

fn from_env(name: &str, fallback: &str) -> PathBuf {
    env::var_os(name).filter(|v| !v.is_empty()).map_or_else(|| home().join(fallback), PathBuf::from)
}

/// Opened from its icon, the app has macOS's bare PATH, without `gh`. This starts it over, in the
/// same process, with the one `sift/install.sh` saved.
pub fn adopt_shell_path() {
    if let (Some(path), Ok(app)) = (env::var_os("SIFT_PATH"), env::current_exe()) {
        let error = Command::new(app).args(env::args_os().skip(1)).env("PATH", path).env_remove("SIFT_PATH").exec();
        eprintln!("Sift could not take over the shell's PATH: {error}");
    }
}

pub fn store() -> PathBuf {
    from_env("SIFT_STORE", ".local/share/sift/reviews")
}

pub fn cache() -> PathBuf {
    from_env("XDG_CACHE_HOME", ".cache").join("sift")
}

pub fn favorite_models() -> PathBuf {
    from_env("XDG_CONFIG_HOME", ".config").join("sift/favorite-models")
}

/// The repository Sift was built from, with the prompts reviews use.
pub fn dotfiles() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("sift/desktop is two levels deep")
}

/// The clone of `owner/repo`, as `sift review` finds it.
pub fn clone_of(repo: &str) -> PathBuf {
    from_env("SIFT_CODE_DIR", "dev").join(repo.rsplit('/').next().unwrap_or(repo))
}
