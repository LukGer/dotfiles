//! What Sift's server and its windows say to each other, as JSON. A window sends commands. The
//! server sends everything there is when a window connects, and from then on whatever changed,
//! always whole, so that a window only ever replaces what it has.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::chat::Turn;
use crate::inbox::{Marking, Update};
use crate::post::Submission;
use crate::pr::PrKey;
use crate::settings::Settings;
use crate::store::{Decision, Finding, Review, Running};
use crate::visual::Run;
use crate::visual_run::{Start, Status};

/// When this version was built. A newer window replaces an older server.
pub const BUILD: &str = env!("SIFT_BUILD");

/// Where the server listens. Only its user can read the file it is in.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Address {
    pub port: u16,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Event {
    Hello { models: Vec<String>, settings: Result<Settings, String> },
    Pr(Dossier),
    Inbox(Update),
    Running(Vec<(PrKey, Running)>),
    /// A review ended without a result. Every window hears it until one says `FailureSeen`.
    ReviewFailed { key: PrKey, text: String },
    Settings(Settings),
    /// The PRs whose flags an agent checks.
    Checking(BTreeSet<PrKey>),
    Captures(Vec<(PrKey, Status)>),
    Chat { key: PrKey, turns: Vec<Turn> },
    /// The answer that is being written, so far.
    Answer { key: PrKey, text: String },
    /// Something that needs you.
    Alert { key: PrKey, text: String },
    Failed(String),
}

/// What Sift has on a PR.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Dossier {
    pub key: PrKey,
    /// The newest first.
    pub reviews: Vec<Review>,
    pub screens: Screens,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Screens {
    pub run: Option<Run>,
    /// Whether the repository has the skill to capture them.
    pub can_capture: bool,
    /// The ids of the ones you have looked at.
    pub looked: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Command {
    /// Loads the inbox again.
    Reload,
    Mark { marking: Marking, keys: Vec<PrKey> },
    /// Loads a PR that may not be in the inbox. Replies with the `Pull` when it is not.
    Load(PrKey),
    /// You opened the PR, so its review is no longer news.
    Opened(PrKey),
    Decide { review: String, finding: usize, decision: Option<Decision> },
    Reword { review: String, finding: usize, comment: String },
    /// Adds a finding of yours, to a review or else to one of its own. Replies with that `Review`.
    Flag { key: PrKey, review: Option<String>, finding: Box<Finding> },
    CheckFlags { review: String },
    Review { key: PrKey, model: String, instructions: String },
    CancelReview(PrKey),
    FailureSeen(PrKey),
    Capture { key: PrKey, start: Start },
    CancelCapture(PrKey),
    Looked { key: PrKey, screens: BTreeSet<String> },
    /// Replies with what was `Posted`.
    Post(Post),
    OpenChat(PrKey),
    Ask { key: PrKey, model: String, question: String },
    StopAnswer(PrKey),
    ForgetChat(PrKey),
    Save(Settings),
    /// Replies with the `Shown` parts of the review's packet.
    Packet { review: String },
    Diff(PrKey),
    /// Replies with the models OpenCode lists.
    Models,
    /// Replies with where the picture is now.
    Picture { url: String },
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Post {
    pub key: PrKey,
    pub head: String,
    /// The pending review that an earlier try left behind.
    pub retry: Option<String>,
    pub submission: Submission,
    pub message: String,
    /// The review that this submits, if there is one.
    pub review: Option<String>,
    /// The positions of its findings to post. Without, only the submission goes to GitHub.
    pub picks: Vec<usize>,
}

pub type Reply = Result<serde_json::Value, String>;


