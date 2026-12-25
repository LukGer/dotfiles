//! The pictures of the open PR.
use std::path::PathBuf;

use rune::Image;

use super::App;
use crate::github;
use crate::protocol::Command;
use crate::visual::Picture;

impl App {
    pub fn picture(&self, picture: &Picture) -> Option<&Image> {
        self.pictures.get(&file_of(picture)?)
    }

    pub fn is_lost(&self, picture: &Picture) -> bool {
        file_of(picture).is_none_or(|file| self.lost.contains(&file) || self.pictures.get(&file).is_some_and(|image| image.error().is_some()))
    }

    pub(super) fn load_pictures(&mut self) {
        let Some(open) = &self.pr else { return };
        let mut missing = Vec::new();
        for picture in open.pictures() {
            match (file_of(&picture), picture) {
                (Some(path), Picture::Url(url)) if !path.exists() => missing.push((path, url)),
                (Some(path), _) => self.show_picture(path),
                (None, _) => {}
            }
        }
        for (path, url) in missing {
            self.ask(Command::Picture { url }, |app, file| match file {
                Ok(path) => app.show_picture(path),
                Err(_) => {
                    app.lost.insert(path);
                }
            });
        }
    }

    fn show_picture(&mut self, path: PathBuf) {
        if let Some(images) = &self.images {
            self.pictures.entry(path).or_insert_with_key(|path| images.file(path, 0.0, 2.0));
        }
    }
}

pub(super) fn file_of(picture: &Picture) -> Option<PathBuf> {
    match picture {
        Picture::File(path) => Some(path.clone()),
        Picture::Url(url) => github::attachment_file(url),
    }
}
