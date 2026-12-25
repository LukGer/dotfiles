use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::process::replace_file;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub optimized_reviews: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { optimized_reviews: true }
    }
}

impl Settings {
    pub fn load(file: &Path) -> Result<Self, String> {
        match fs::read(file) {
            Ok(data) => serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", file.display())),
        }
    }

    pub fn toggle_reviews(&mut self, file: &Path) -> Result<(), String> {
        let next = Self { optimized_reviews: !self.optimized_reviews };
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        replace_file(file, format!("{:#}\n", serde_json::json!(next)))?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Scratch;

    #[test]
    fn reviews_default_to_optimized_and_only_change_when_saved() {
        let dir = Scratch::new("settings").unwrap();
        let file = dir.0.join("sift/settings.json");
        let mut settings = Settings::load(&file).unwrap();
        assert!(settings.optimized_reviews);
        for expected in [false, true] {
            settings.toggle_reviews(&file).unwrap();
            assert_eq!(Settings::load(&file).unwrap().optimized_reviews, expected);
        }
        assert!(settings.toggle_reviews(&file.join("bad")).is_err());
        assert!(settings.optimized_reviews);
    }
}
