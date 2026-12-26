//! The small files the daemon keeps in its data directory: how they are
//! written, and changed by one daemon at a time.

use std::fs::{DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use gypaete_proto::{ErrorCode, ErrorReply};

/// Creates a directory and those above it, for the user alone.
pub(crate) fn create_dir(path: &Path) -> Result<(), ErrorReply> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|error| cannot("create", path, &error))
}

/// Puts `text` in the file `name` of `directory`, which is created if need
/// be. It is written beside the file, then put in its place: a reader never
/// sees half of it, and a crash leaves the old one.
pub(crate) fn replace(directory: &Path, name: &str, text: &str) -> Result<(), ErrorReply> {
    create_dir(directory)?;
    let (path, beside) = (directory.join(name), directory.join(format!("{name}.new")));
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    written.map_err(|error| cannot("write", &beside, &error))?;
    std::fs::rename(&beside, &path).map_err(|error| cannot("write", &path, &error))
}

/// Takes the lock `name` of `directory`, which is created if need be, until
/// what is returned is dropped: another daemon can share the directory.
pub(crate) fn lock(directory: &Path, name: &str) -> Result<File, ErrorReply> {
    create_dir(directory)?;
    let path = directory.join(name);
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|error| cannot("open", &path, &error))?;
    lock.lock().map_err(|error| cannot("lock", &path, &error))?;
    Ok(lock)
}

/// Reads a file; `None` when it is not there.
pub(crate) fn read(path: &Path) -> Result<Option<String>, ErrorReply> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(cannot("read", path, &error)),
    }
}

pub(crate) fn cannot(what: &str, path: &Path, error: &io::Error) -> ErrorReply {
    ErrorReply::new(
        ErrorCode::Failed,
        format!("cannot {what} {}: {error}", path.display()),
    )
}

/// A file that the thread which owns the state of the daemon keeps: it is
/// written as a whole by a thread of its own, since that one waits for no
/// disk. What was last given is written when this is dropped.
pub(crate) struct Keeper {
    directory: PathBuf,
    name: &'static str,
    /// Gives the text to the thread that writes it, and that thread. `None`
    /// when it could not be started: the text is then written at once.
    writer: Option<(Sender<String>, JoinHandle<()>)>,
}

impl Drop for Keeper {
    /// Returns once the file is written as it last was.
    fn drop(&mut self) {
        if let Some((texts, thread)) = self.writer.take() {
            // The thread writes what it was given, then finds nothing more.
            drop(texts);
            let _ = thread.join();
        }
    }
}

impl Keeper {
    /// Nothing is written before it is told to be.
    pub(crate) fn new(directory: &Path, name: &'static str) -> Self {
        let (texts, to_write) = mpsc::channel::<String>();
        let writer = {
            let directory = directory.to_owned();
            thread::Builder::new()
                .name("gypaete-records".to_owned())
                .spawn(move || {
                    while let Ok(mut text) = to_write.recv() {
                        // Only the last one is worth the disk.
                        while let Ok(newer) = to_write.try_recv() {
                            text = newer;
                        }
                        write_or_say_why(&directory, name, &text);
                    }
                })
        };
        Self {
            directory: directory.to_owned(),
            name,
            writer: writer.ok().map(|thread| (texts, thread)),
        }
    }

    /// Has the file written, without waiting for it.
    pub(crate) fn write(&self, text: String) {
        match &self.writer {
            // Fails only when the thread is gone, which it is not before
            // this is.
            Some((texts, _)) => drop(texts.send(text)),
            None => write_or_say_why(&self.directory, self.name, &text),
        }
    }
}

/// Writes a file for the user alone. What prevents it is said and no more:
/// everything goes on all the same, and is only not found again later.
fn write_or_say_why(directory: &Path, name: &str, text: &str) {
    if let Err(error) = write(directory, name, text) {
        log::warn!("cannot write {}: {error}", directory.join(name).display());
    }
}

/// Writes a file for the user alone. It is written beside the file, then put
/// in its place: a crash leaves the file as it was, never half of one.
pub(crate) fn write(directory: &Path, name: &str, text: &str) -> io::Result<()> {
    let file = directory.join(name);
    let beside = directory.join(format!("{name}.new"));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .and_then(|()| {
            let mut file = File::options()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&beside)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&beside, &file))
}
