//! Being told when a file appears in a directory, by the kernel: the icon
//! starts no daemon, and has to know when one is there, or a window.

use std::io;
use std::mem::MaybeUninit;
use std::path::Path;
use std::thread;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

/// Calls `appeared` with the name of each file that appears in `directory`,
/// created there or moved there, from a thread of its own and for as long
/// as the process runs. The directory has to exist.
///
/// What was there before this was called is not told: whoever calls it
/// looks once afterwards.
pub(crate) fn appearances(
    directory: &Path,
    appeared: impl Fn(&str) + Send + 'static,
) -> io::Result<()> {
    let watch = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(&watch, directory, WatchFlags::CREATE | WatchFlags::MOVED_TO)?;
    thread::Builder::new()
        .name("gypaete-tray-watch".to_owned())
        .spawn(move || {
            let mut buffer = [MaybeUninit::uninit(); 1024];
            let mut events = inotify::Reader::new(watch, &mut buffer);
            loop {
                match events.next() {
                    Ok(event) => {
                        let name = event.file_name().and_then(|name| name.to_str().ok());
                        if let Some(name) = name {
                            appeared(name);
                        }
                    }
                    Err(rustix::io::Errno::INTR) => {}
                    Err(error) => {
                        log::warn!(
                            "no longer told when a daemon starts or a window opens: {error}"
                        );
                        return;
                    }
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_file_that_appears_is_told_and_one_that_changes_is_not() {
        let directory = std::env::temp_dir().join(format!("gypaete-watch-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("create the directory");
        std::fs::write(directory.join("daemon.sock"), "there before").expect("write");

        let (sender, told) = mpsc::channel();
        appearances(&directory, move |name| {
            let _ = sender.send(name.to_owned());
        })
        .expect("the directory is watched");
        let patience = Duration::from_secs(20);

        // What was there being written to, or removed, says nothing.
        std::fs::write(directory.join("daemon.sock"), "written again").expect("write");
        std::fs::remove_file(directory.join("daemon.sock")).expect("remove");
        assert!(told.try_recv().is_err());

        std::fs::write(directory.join("daemon.sock"), "created").expect("write");
        assert_eq!(told.recv_timeout(patience).as_deref(), Ok("daemon.sock"));
        std::fs::remove_file(directory.join("daemon.sock")).expect("remove");

        // Put there under its name, as a file that is written aside first.
        std::fs::write(directory.join("aside"), "moved").expect("write");
        assert_eq!(told.recv_timeout(patience).as_deref(), Ok("aside"));
        std::fs::rename(directory.join("aside"), directory.join("tray.next")).expect("rename");
        assert_eq!(told.recv_timeout(patience).as_deref(), Ok("tray.next"));
        assert!(told.try_recv().is_err());
        std::fs::remove_dir_all(&directory).expect("remove the directory");
    }
}
