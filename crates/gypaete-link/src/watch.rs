//! What the kernel tells of the data directory: the book of the computers
//! was changed, by `gypaete computer forget` or by hand, and the link reads
//! it again at once (ADR 0051).

use std::io;
use std::mem::MaybeUninit;
use std::path::Path;
use std::thread;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

/// Calls `changed` each time the file `name` of `directory` is written,
/// put in place, or removed.
pub(crate) fn changes(
    directory: &Path,
    name: &'static str,
    changed: impl Fn() + Send + 'static,
) -> io::Result<()> {
    let watch = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(
        &watch,
        directory,
        WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE | WatchFlags::CREATE,
    )?;
    thread::Builder::new()
        .name("gypaete-link-watch".to_owned())
        .spawn(move || {
            let mut buffer = [MaybeUninit::uninit(); 1024];
            let mut events = inotify::Reader::new(watch, &mut buffer);
            loop {
                match events.next() {
                    Ok(event) => {
                        let is_it = event
                            .file_name()
                            .is_some_and(|file| file.to_bytes() == name.as_bytes());
                        if is_it {
                            changed();
                        }
                    }
                    Err(rustix::io::Errno::INTR) => {}
                    Err(error) => {
                        log::error!("no longer told when the list of computers changes: {error}");
                        return;
                    }
                }
            }
        })?;
    Ok(())
}
