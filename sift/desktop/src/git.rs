//! What Sift asks of a git repository. The agents only read; every git write is here.
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths;
use crate::pr::PrKey;
use crate::process::{run, run_with_input};

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.current_dir(dir).args(args);
    command
}

pub fn bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    run(&mut command(dir, args))
}

pub fn text(dir: &Path, args: &[&str]) -> Result<String, String> {
    bytes(dir, args).map(|out| String::from_utf8_lossy(&out).into_owned())
}

pub fn text_with_input(dir: &Path, args: &[&str], input: &str) -> Result<String, String> {
    run_with_input(&mut command(dir, args), input).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// The tree that merging `ours` and `theirs` over `merge_base` gives, also when they conflict.
pub fn merged_tree(dir: &Path, merge_base: &str, ours: &str, theirs: &str) -> Result<String, String> {
    let out = command(dir, &["merge-tree", "--write-tree", &format!("--merge-base={merge_base}"), ours, theirs]).output().map_err(|e| e.to_string())?;
    // Exit 1 means conflicts: the tree still exists, with markers in the conflicted files.
    if !matches!(out.status.code(), Some(0 | 1)) {
        return Err(format!("git merge-tree: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or_default().to_owned())
}

/// Line `line` of `file` at `commit`, counted from 1.
pub fn line_at(dir: &Path, commit: &str, file: &str, line: u32) -> Option<String> {
    let index = (line as usize).checked_sub(1)?;
    text(dir, &["show", &format!("{commit}:{file}")]).ok()?.lines().nth(index).map(str::to_owned)
}

/// The clone of the PR's repository, by its origin over SSH or HTTPS.
pub fn clone_for(key: &PrKey) -> Result<PathBuf, String> {
    let dir = paths::clone_of(key);
    let found = text(&dir, &["remote", "get-url", "origin"]).is_ok_and(|url| hosts(url.trim(), &key.repo));
    if found { Ok(dir) } else { Err(format!("No clone of {} in {}", key.repo, dir.parent().unwrap_or(&dir).display())) }
}

fn hosts(url: &str, repo: &str) -> bool {
    url.strip_suffix(".git").unwrap_or(url).strip_suffix(repo).is_some_and(|host| host.ends_with([':', '/']))
}

/// Makes sure the clone has `commit`, fetching it when it does not.
pub fn need(clone: &Path, commit: &str) -> Result<(), String> {
    if text(clone, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_err() {
        text(clone, &["fetch", "-q", "origin", commit])?;
    }
    Ok(())
}

/// Fetches a PR's head and the branch it goes into.
pub fn fetch_pr(clone: &Path, key: &PrKey, head: &str, base: &str) -> Result<(), String> {
    let base = format!("+refs/heads/{base}:refs/remotes/origin/{base}");
    text(clone, &["fetch", "-q", "origin", &format!("refs/pull/{}/head", key.number), &base])
        .or_else(|_| text(clone, &["fetch", "-q", "origin", head, &base]))
        .map(drop)
        .map_err(|error| format!("{error}\nCould not fetch {} into {}.", key.id(), clone.display()))
}

/// Where `head` left the pinned base commit.
pub fn merge_base(clone: &Path, base: &str, head: &str) -> Option<String> {
    text(clone, &["merge-base", base, head]).ok().map(|commit| commit.trim().to_owned())
}

/// Keeps `dir` a detached checkout of the newest commit on origin's default branch, whatever the
/// clone itself has checked out or fetched. Changes made in `dir` are thrown away.
pub fn check_out_default_branch(clone: &Path, dir: &Path) -> Result<(), String> {
    // Not FETCH_HEAD, which a review that fetches at the same time overwrites.
    const NEWEST: &str = "refs/sift/default-branch";
    text(clone, &["fetch", "-q", "origin", &format!("+HEAD:{NEWEST}")])?;
    if dir.is_dir() {
        text(dir, &["-c", "core.hooksPath=/dev/null", "checkout", "-q", "--force", "--detach", NEWEST]).map(drop)
    } else {
        add_worktree(clone, dir, NEWEST)
    }
}

/// `--force` takes over from a worktree whose directory was deleted.
fn add_worktree(clone: &Path, dir: &Path, commit: &str) -> Result<(), String> {
    text(clone, &["-c", "core.hooksPath=/dev/null", "worktree", "add", "-q", "--force", "--detach", &dir.to_string_lossy(), commit])
        .map(drop)
        .map_err(|error| format!("{error}\nCould not create {}.", dir.display()))
}

pub fn remove_worktree(clone: &Path, dir: &Path) -> Result<(), String> {
    text(clone, &["worktree", "remove", "--force", &dir.to_string_lossy()]).map(drop)
}

/// A detached checkout of one commit for an agent to work in, removed when dropped.
pub struct Worktree {
    clone: PathBuf,
    pub dir: PathBuf,
}

impl Worktree {
    /// Takes over a checkout that an interrupted run left in `dir`.
    pub fn new(clone: &Path, dir: PathBuf, commit: &str) -> Result<Worktree, String> {
        if !dir.is_dir() {
            add_worktree(clone, &dir, commit)?;
        }
        Ok(Worktree { clone: clone.into(), dir })
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        if let Err(error) = remove_worktree(&self.clone, &self.dir) {
            eprintln!("{error}");
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::fs;

    use super::*;
    use crate::process::Scratch;

    /// A repository to commit to.
    pub struct Repo(Scratch);

    impl Repo {
        pub fn new() -> Repo {
            let repo = Repo(Scratch::new("repo").unwrap());
            repo.git(&["init", "-q"]);
            repo
        }

        pub fn dir(&self) -> &Path {
            &self.0.0
        }

        pub fn git(&self, args: &[&str]) -> String {
            text(self.dir(), &[&["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"], args].concat()).unwrap().trim().to_owned()
        }

        pub fn commit(&self, files: &[(&str, &[u8])], message: &str) -> String {
            for (name, content) in files {
                let file = self.dir().join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, content).unwrap();
            }
            self.git(&["add", "."]);
            self.git(&["commit", "-qm", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    #[test]
    fn a_clone_belongs_to_the_repository_its_origin_names() {
        for (url, belongs) in [
            ("git@github.com:o/r.git", true),
            ("https://github.com/o/r", true),
            ("git@github.com:foo/r.git", false),
            ("git@github.com:xo/r.git", false),
        ] {
            assert_eq!(hosts(url, "o/r"), belongs, "{url}");
        }
    }
}
