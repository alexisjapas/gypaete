//! The files of a commit, and not those of the folder, which can have been
//! changed since: what a version holds is what is committed. As for those of
//! the folder, what is read has a limit, and no link is followed.

use std::path::Path;

use gypaete_git::Git;

use super::look::Found;
use crate::launcher::Report;
use crate::overview::text_of;

#[derive(Clone, Copy)]
pub(super) struct Committed<'a> {
    pub(super) git: &'a dyn Git,
    pub(super) at: &'a Path,
    pub(super) commit: &'a str,
}

impl Committed<'_> {
    /// The names of what is in a folder; `""` is the top.
    pub(super) fn names(&self, folder: &str) -> Found<Vec<String>> {
        match self.tree(folder) {
            Found::There(tree) => match self.git.names(self.at, &tree) {
                Ok(names) => Found::There(names),
                Err(error) => cannot(&error),
            },
            Found::NotThere => Found::NotThere,
            Found::CannotTell(why) => Found::CannotTell(why),
        }
    }

    /// The text of each of these files of a folder, no more than `most`
    /// bytes: one that is larger, and a link, cannot be told.
    pub(super) fn texts(
        &self,
        folder: &str,
        names: &[&str],
        most: usize,
    ) -> Found<Vec<Found<String>>> {
        let tree = match self.tree(folder) {
            Found::There(tree) => tree,
            Found::NotThere => return Found::NotThere,
            Found::CannotTell(why) => return Found::CannotTell(why),
        };
        let there = match self.names(folder) {
            Found::There(there) => there,
            Found::NotThere => return Found::NotThere,
            Found::CannotTell(why) => return Found::CannotTell(why),
        };
        let files = match self.git.files(self.at, &tree) {
            Ok(files) => files,
            Err(error) => return cannot(&error),
        };
        let file = |name: &str| files.iter().find(|file| file.name == name);
        let is_read = |name: &&&str| file(name).is_some_and(|file| file.size <= most as u64);
        let read: Vec<&str> = names.iter().filter(is_read).copied().collect();
        let objects = read.iter().filter_map(|name| file(name));
        let objects: Vec<&str> = objects.map(|file| file.object.as_str()).collect();
        let texts = match self.git.blobs(self.at, &objects) {
            Ok(texts) => texts,
            Err(error) => return cannot(&error),
        };
        let mut texts = texts.into_iter().map(text_of);
        let text = |name: &&str| {
            if read.contains(name) {
                let missing = || Found::CannotTell("cannot be read".to_owned());
                texts.next().map_or_else(missing, Found::There)
            } else if file(name).is_some() {
                Found::CannotTell("is too long to be read".to_owned())
            } else if there.iter().any(|there| there == name) {
                Found::CannotTell("is not a file".to_owned())
            } else {
                Found::NotThere
            }
        };
        Found::There(names.iter().map(text).collect())
    }

    fn tree(&self, folder: &str) -> Found<String> {
        if folder.is_empty() {
            return Found::There(self.commit.to_owned());
        }
        match self.git.trees(self.at, &[self.commit], folder) {
            Ok(trees) => match trees.into_iter().next().flatten() {
                Some(tree) => Found::There(tree),
                None => Found::NotThere,
            },
            Err(error) => cannot(&error),
        }
    }
}

fn cannot<T>(error: &gypaete_git::GitError) -> Found<T> {
    log::warn!("a commit cannot be looked at: {}", Report(error));
    Found::CannotTell("cannot be read".to_owned())
}
