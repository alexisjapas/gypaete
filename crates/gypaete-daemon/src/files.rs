//! The small files the daemon keeps in its data directory: how they are
//! written, and changed by one daemon at a time.

use std::fs::{DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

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

fn cannot(what: &str, path: &Path, error: &io::Error) -> ErrorReply {
    ErrorReply::new(
        ErrorCode::Failed,
        format!("cannot {what} {}: {error}", path.display()),
    )
}
