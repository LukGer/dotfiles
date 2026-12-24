//! Which pull request something is about.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
pub struct PrKey {
    pub repo: String,
    #[serde(rename = "pr")]
    pub number: u64,
}

impl PrKey {
    pub fn new(repo: impl Into<String>, number: u64) -> PrKey {
        PrKey { repo: repo.into(), number }
    }

    /// `owner/repo#42`, as the inbox and the command line write it.
    pub fn id(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    pub fn parse(id: &str) -> Option<PrKey> {
        let (repo, number) = id.split_once('#')?;
        repo.contains('/').then_some(PrKey::new(repo, number.parse().ok()?))
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}/pull/{}", self.repo, self.number)
    }

    /// The repository without its owner.
    pub fn repo_name(&self) -> &str {
        self.repo.rsplit('/').next().unwrap_or(&self.repo)
    }

    /// `unity #15543`
    pub fn short(&self) -> String {
        format!("{} #{}", self.repo_name(), self.number)
    }

    /// `owner_repo__42`, as files are named.
    pub fn file_name(&self) -> String {
        format!("{}__{}", self.repo.replace('/', "_"), self.number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pr_id_needs_a_repository_and_a_number() {
        for (id, key) in [("o/r#4", Some(PrKey::new("o/r", 4))), ("r#4", None), ("o/r", None), ("o/r#x", None)] {
            assert_eq!(PrKey::parse(id), key, "{id}");
            assert!(key.is_none_or(|key| key.id() == id));
        }
    }
}
