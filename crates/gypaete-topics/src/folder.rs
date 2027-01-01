//! The folder of the topics of a project, and what its files are called.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use crate::roadmap::is_tied;
use crate::text::Topic;

/// Where the topics are, from the top of a working tree.
pub const DIRECTORY: &str = ".gypaete/topics";

/// The most bytes of a file that are read. A topic is a page at most.
pub const MOST_BYTES: u64 = 64 << 10;

/// The longest name that is made from a title.
const LONGEST_NAME: usize = 48;

const EXTENSION: &str = ".md";

/// The topics of one working tree.
#[derive(Clone, Debug)]
pub struct Topics {
    top: PathBuf,
    directory: PathBuf,
}

/// One file of the folder.
#[derive(Debug)]
pub struct Entry {
    /// What the topic is called: the name of its file, without `.md`.
    pub name: String,
    /// What it says, or why it cannot be read.
    pub topic: Result<Topic, TopicsError>,
}

#[derive(Debug, thiserror::Error)]
pub enum TopicsError {
    #[error(
        "{0:?} cannot be the name of a topic: it is made of lowercase letters, digits and \
         hyphens, such as \"project-page\""
    )]
    NotAName(String),
    #[error("there is no topic {0:?} here")]
    Missing(String),
    #[error("there is a topic {0:?} already")]
    Exists(String),
    #[error("{} is longer than {} KB, which no topic is", .0.display(), MOST_BYTES >> 10)]
    TooLong(PathBuf),
    #[error("{} is not text in UTF-8", .0.display())]
    NotText(PathBuf),
    #[error("{} is a link that leads out of the working tree: it is not followed", .0.display())]
    Outside(PathBuf),
    /// A link could lead anywhere on the computer.
    #[error("{} is not a plain file", .0.display())]
    NotAFile(PathBuf),
    #[error("cannot read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot write {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl Topics {
    /// Those of the working tree whose top is `top`. The folder does not
    /// have to exist.
    #[must_use]
    pub fn of(top: &Path) -> Self {
        Self {
            top: top.to_owned(),
            directory: top.join(DIRECTORY),
        }
    }

    /// Refuses a folder that is elsewhere than in the working tree, by a link
    /// on the way to it: a repository can come from anywhere, and what is out
    /// of it is neither its to show nor to change. One that does not exist is
    /// fine, if it would be made inside.
    fn check_place(&self) -> Result<(), TopicsError> {
        let cannot = |source| TopicsError::Read {
            path: self.directory.clone(),
            source,
        };
        let top = match self.top.canonicalize() {
            Ok(top) => top,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(cannot(error)),
        };
        for part in Path::new(DIRECTORY).ancestors() {
            let path = self.top.join(part);
            // The link itself is looked at: one that leads nowhere is there.
            if part.as_os_str().is_empty() || fs::symlink_metadata(&path).is_err() {
                continue;
            }
            let is_inside = path.canonicalize().is_ok_and(|real| real.starts_with(&top));
            if !is_inside {
                return Err(TopicsError::Outside(path));
            }
        }
        Ok(())
    }

    /// Where the file of a topic is, whether it exists or not.
    #[must_use]
    pub fn path(&self, name: &str) -> PathBuf {
        self.directory.join(format!("{name}{EXTENSION}"))
    }

    /// Every topic, by name. A file that cannot be read is one of them, and
    /// hides none of the others.
    pub fn list(&self) -> Result<Vec<Entry>, TopicsError> {
        let names = self.names()?;
        let entries = names.into_iter().map(|name| Entry {
            topic: self.read(&name),
            name,
        });
        Ok(entries.collect())
    }

    /// What the topics are called, in the order of the alphabet. None of the
    /// files is read.
    pub fn names(&self) -> Result<Vec<String>, TopicsError> {
        self.check_place()?;
        let cannot = |source| TopicsError::Read {
            path: self.directory.clone(),
            source,
        };
        let files = match fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(cannot(error)),
        };
        let mut names = Vec::new();
        for file in files {
            let file = file.map_err(cannot)?.file_name();
            if let Some(name) = file.to_str().and_then(name_of_file) {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn read(&self, name: &str) -> Result<Topic, TopicsError> {
        self.text(name).map(Topic::read)
    }

    /// The file of a topic as it is, for who has no need of what it says.
    pub fn text(&self, name: &str) -> Result<String, TopicsError> {
        if !can_be_read(name) {
            return Err(TopicsError::NotAName(name.to_owned()));
        }
        self.check_place()?;
        let path = self.path(name);
        let cannot = |source: io::Error| match source.kind() {
            io::ErrorKind::NotFound => TopicsError::Missing(name.to_owned()),
            _ => TopicsError::Read {
                path: path.clone(),
                source,
            },
        };
        // Looked at before it is opened: opening a pipe waits.
        if !fs::symlink_metadata(&path).map_err(cannot)?.is_file() {
            return Err(TopicsError::NotAFile(path));
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .and_then(|file| file.take(MOST_BYTES + 1).read_to_end(&mut bytes))
            .map_err(cannot)?;
        if bytes.len() as u64 > MOST_BYTES {
            return Err(TopicsError::TooLong(path));
        }
        String::from_utf8(bytes).map_err(|_| TopicsError::NotText(path))
    }

    /// Writes the file of a new topic. One that is there is left alone.
    pub fn create(&self, name: &str, topic: &Topic) -> Result<PathBuf, TopicsError> {
        if !is_name(name) {
            return Err(TopicsError::NotAName(name.to_owned()));
        }
        self.check_place()?;
        let path = self.path(name);
        let cannot = |source: io::Error| match source.kind() {
            io::ErrorKind::AlreadyExists => TopicsError::Exists(name.to_owned()),
            _ => TopicsError::Write {
                path: path.clone(),
                source,
            },
        };
        fs::create_dir_all(&self.directory).map_err(|source| TopicsError::Write {
            path: self.directory.clone(),
            source,
        })?;
        fs::File::create_new(&path)
            .and_then(|mut file| file.write_all(topic.text().as_bytes()))
            .map_err(cannot)?;
        Ok(path)
    }

    /// Waits until nobody else changes the topics, and keeps others from it
    /// until what is returned is dropped. A topic that is to be changed is
    /// read after this: read before, it may be out of date once written.
    pub fn hold(&self) -> Result<Held<'_>, TopicsError> {
        self.check_place()?;
        let lock = match fs::File::open(&self.directory) {
            // Where files cannot be locked, it is as if nobody else was there.
            Ok(folder) => folder.lock().is_ok().then_some(folder),
            // There is nothing to change.
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(TopicsError::Read {
                    path: self.directory.clone(),
                    source,
                });
            }
        };
        Ok(Held {
            topics: self,
            _lock: lock,
        })
    }

    fn write(&self, name: &str, topic: &Topic) -> Result<(), TopicsError> {
        if !can_be_read(name) {
            return Err(TopicsError::NotAName(name.to_owned()));
        }
        self.check_place()?;
        let path = self.path(name);
        let beside = self
            .directory
            .join(format!(".{name}{EXTENSION}.{}", std::process::id()));
        let written = fs::write(&beside, topic.text())
            .and_then(|()| fs::set_permissions(&beside, fs::metadata(&path)?.permissions()))
            .and_then(|()| fs::rename(&beside, &path));
        written.map_err(|source| {
            let _ = fs::remove_file(&beside);
            TopicsError::Write { path, source }
        })
    }
}

/// The topics of a working tree while nobody else changes them.
#[derive(Debug)]
pub struct Held<'a> {
    topics: &'a Topics,
    /// The folder itself, for no other file to be left there. Let go of when
    /// it is closed, be it by the end of the process.
    _lock: Option<fs::File>,
}

impl Held<'_> {
    pub fn read(&self, name: &str) -> Result<Topic, TopicsError> {
        self.topics.read(name)
    }

    /// Writes a topic that was read in its place, beside it first, so that
    /// nobody reads half of it.
    pub fn write(&self, name: &str, topic: &Topic) -> Result<(), TopicsError> {
        self.topics.write(name, topic)
    }
}

/// The topics a branch works on, by name: the one that has the name of the
/// branch, and those that name it.
#[must_use]
pub fn on<'a>(entries: &'a [Entry], branch: &str) -> Vec<&'a str> {
    let tied = |entry: &&Entry| is_tied(&entry.name, branch, entry.topic.as_ref().ok());
    let tied = entries.iter().filter(tied);
    tied.map(|entry| entry.name.as_str()).collect()
}

/// The topic a file of the folder is about. `None` for what is not a topic:
/// hidden files, and a word on the folder.
#[must_use]
pub fn name_of_file(file: &str) -> Option<&str> {
    let name = file.strip_suffix(EXTENSION)?;
    (can_be_read(name) && !name.eq_ignore_ascii_case("readme")).then_some(name)
}

/// Whether a topic made here can have this name.
#[must_use]
pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name != "readme"
        && name.len() <= 2 * LONGEST_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Whether a file made by hand can have this name: anything that is one file
/// of the folder and is not hidden.
fn can_be_read(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

/// The name of a topic, made from its title: "La page d'accueil" is
/// `la-page-d-accueil`. `None` when the title has no letter that a name can
/// have.
#[must_use]
pub fn name_of(title: &str) -> Option<String> {
    let mut name = String::new();
    for letter in title.chars().flat_map(char::to_lowercase) {
        match plain(letter) {
            Some(letters) => name.push_str(letters),
            None if letter.is_ascii_alphanumeric() => name.push(letter),
            // An accent written apart from its letter.
            None if ('\u{300}'..='\u{36f}').contains(&letter) => {}
            None if name.ends_with('-') || name.is_empty() => {}
            None => name.push('-'),
        }
    }
    if name.len() > LONGEST_NAME {
        // Between two words, unless the first one is longer than that.
        let end = name[..=LONGEST_NAME].rfind('-').unwrap_or(LONGEST_NAME);
        name.truncate(end);
    }
    name.truncate(name.trim_end_matches('-').len());
    is_name(&name).then_some(name)
}

/// The letters without accents that stand for one of the languages of
/// Europe.
fn plain(letter: char) -> Option<&'static str> {
    Some(match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ą' => "a",
        'ç' | 'ć' | 'č' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
        'ł' => "l",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => "o",
        'ř' => "r",
        'ś' | 'š' => "s",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'æ' => "ae",
        'œ' => "oe",
        'ß' => "ss",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
