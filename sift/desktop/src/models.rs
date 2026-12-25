//! Which models Sift offers and uses.
use std::fs;

use crate::paths;

/// Reviews from a shell that name no model.
pub const REVIEW: &str = "openai/gpt-6.2-sol#low";
const ULTRAFAST: &str = "openai/gpt-6.2-sol-ultrafast#low";
/// Checking flags, when the review does not say what its middle model was.
pub const FLAGS: &str = "claude-agent/sonnet#high";
const FAVORITES: [&str; 4] = [REVIEW, "claude-agent/opus#medium", "openai/gpt-6.3-astra#high", ULTRAFAST];

/// The models you choose from, the first one chosen at the start.
pub fn favorites() -> Vec<String> {
    chosen(&fs::read_to_string(paths::favorite_models()).unwrap_or_default())
}

/// The models to offer until the server has said which.
pub fn usual() -> Vec<String> {
    chosen("")
}

fn chosen(saved: &str) -> Vec<String> {
    let saved: Vec<&str> = saved.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    (if saved.is_empty() { &FAVORITES[..] } else { &saved }).iter().map(|model| (*model).to_owned()).collect()
}

/// `claude-agent/opus#high` reads as `opus high`.
pub fn short(model: &str) -> String {
    model.rsplit('/').next().unwrap_or(model).replace('#', " ")
}

#[derive(Debug, PartialEq)]
pub struct Tiers {
    pub middle: String,
    pub verification: String,
}

impl Tiers {
    pub fn of(model: &str) -> Tiers {
        let (middle, verification) = match model.split_once('/') {
            Some(("claude-agent", _)) => ("claude-agent/sonnet#high", "claude-agent/haiku"),
            Some(("openai", _)) if model == REVIEW => ("openai/gpt-6.1-terra#high", "openai/gpt-6-luna-fast#low"),
            Some(("openai", name)) if name.contains("-ultrafast") => ("openai/gpt-6.1-terra-fast#high", "openai/gpt-6-luna-fast#low"),
            Some(("openai", name)) if name.contains("-fast") => ("openai/gpt-6.1-terra-fast#high", "openai/gpt-6-luna-fast"),
            Some(("openai", _)) => ("openai/gpt-6.1-terra#high", "openai/gpt-6-luna"),
            _ => (model, model),
        };
        let or = |name: &str, tier: &str| std::env::var(name).ok().filter(|model| !model.is_empty()).unwrap_or_else(|| tier.to_owned());
        Tiers { middle: or("SIFT_MIDDLE_MODEL", middle), verification: or("SIFT_VERIFY_MODEL", verification) }
    }
}

/// Fails when OpenCode lacks a model that is needed. A provider with no models at all is not
/// logged in.
pub fn require(needed: &[&str], available: &[String]) -> Result<(), String> {
    for model in needed {
        let provider = model.split('/').next().unwrap_or_default();
        if !available.iter().any(|listed| listed.starts_with(&format!("{provider}/"))) {
            return Err(format!("OpenCode has no {provider} models. Log in with: opencode auth login {provider}"));
        }
        let name = model.split('#').next().unwrap_or_default();
        if !available.iter().any(|listed| listed == name) {
            return Err(format!("{model} is not in `opencode models`."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cheaper_passes_use_the_same_provider_and_speed() {
        for (model, cheaper, fast) in [("claude-agent/opus#medium", true, false), ("openai/strong#high", true, false), ("openai/strong-fast#high", true, true), ("xai/grok", false, false)] {
            let Tiers { middle, verification } = Tiers::of(model);
            for tier in [middle, verification] {
                assert_eq!(tier.split('/').next(), model.split('/').next(), "{model}");
                assert_eq!((tier != model, tier.contains("-fast")), (cheaper, fast), "{tier} for {model}");
            }
        }
    }
}
