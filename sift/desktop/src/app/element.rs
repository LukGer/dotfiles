//! The names of the elements that keys scroll to and focus. The pages give them.
use crate::pr::PrKey;

/// The text being written, also where it is an annotation of the changes.
pub const DRAFT: &str = "draft";
pub const SEARCH: &str = "search";
pub const MODEL_SEARCH: &str = "model-search";
pub const QUESTION: &str = "question";
pub const CONVERSATION: &str = "conversation";

pub fn row(key: &PrKey) -> String {
    format!("pr-{}-{}", key.repo, key.number)
}

pub fn model(model: &str) -> String {
    format!("model-{model}")
}

pub fn shot(shot: usize) -> String {
    format!("shot-{shot}")
}

pub fn file(file: usize) -> String {
    format!("file-{file}")
}
