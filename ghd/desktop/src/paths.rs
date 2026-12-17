//! Where ghd keeps its files. The app reads the same ones as the terminal version.
use std::env;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_default())
}

fn from_env(name: &str, fallback: &str) -> PathBuf {
    env::var_os(name).filter(|v| !v.is_empty()).map_or_else(|| home().join(fallback), PathBuf::from)
}

/// Opened from its icon, the app has macOS's bare PATH, without `gh`. This starts it over, in the
/// same process, with the one `ghd app` saved.
pub fn adopt_shell_path() {
    if let (Some(path), Ok(app)) = (env::var_os("GHD_PATH"), env::current_exe()) {
        let error = Command::new(app).args(env::args_os().skip(1)).env("PATH", path).env_remove("GHD_PATH").exec();
        eprintln!("ghd could not take over the shell's PATH: {error}");
    }
}

pub fn store() -> PathBuf {
    from_env("GHD_STORE", ".local/share/gh-dash-reviews")
}

pub fn cache() -> PathBuf {
    from_env("XDG_CACHE_HOME", ".cache").join("ghd")
}

pub fn favorite_models() -> PathBuf {
    from_env("XDG_CONFIG_HOME", ".config").join("ghd/favorite-models")
}

pub fn ghd() -> PathBuf {
    from_env("GHD_BIN", ".dotfiles/bin/ghd")
}

/// The clone of `owner/repo`, as `ghd review` finds it.
pub fn clone_of(repo: &str) -> PathBuf {
    from_env("GHD_CODE_DIR", "dev").join(repo.rsplit('/').next().unwrap_or(repo))
}
