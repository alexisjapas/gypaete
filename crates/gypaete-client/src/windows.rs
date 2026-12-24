//! The windows that are open, and what they are asked: how the icon of the
//! notification area knows that there is one, hides it, and leads it to a
//! session (ADR 0040).
//!
//! Each window listens on a socket of its own in a directory that all
//! watch. Being connected to it is what says that the window is there: the
//! kernel ends the connection with the window, however it ended.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;

use gypaete_proto::SessionId;
use gypaete_proto::local::RuntimeDir;
use parking_lot::Mutex;

/// What the name of the socket of a window ends with. One that is not
/// listened on yet has another.
const SOCKET: &str = "sock";

const HIDE: &str = "hide";
const SHOW: &str = "show";

/// What a window is asked. Each is a line of text: a window that does not
/// know one leaves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    /// Close, as its user would close it. The sessions go on, and the next
    /// window is as this one was left.
    Hide,
    /// Come to the front, on this session if one is named.
    Show(Option<SessionId>),
}

impl WindowRequest {
    fn to_line(&self) -> String {
        match self {
            Self::Hide => format!("{HIDE}\n"),
            Self::Show(None) => format!("{SHOW}\n"),
            Self::Show(Some(session)) => format!("{SHOW} {session}\n"),
        }
    }

    fn from_line(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        match (words.next()?, words.next()) {
            (HIDE, None) => Some(Self::Hide),
            (SHOW, session) => Some(Self::Show(session.map(SessionId::new))),
            _ => None,
        }
    }
}

/// Says that a window is open, for as long as this lives.
#[derive(Debug)]
pub struct WindowSocket {
    path: PathBuf,
    listening: Arc<Listening>,
}

#[derive(Debug, Default)]
struct Listening {
    over: AtomicBool,
    /// Those that are connected, to hang up on when the window closes.
    connected: Mutex<Vec<UnixStream>>,
}

impl WindowSocket {
    /// Says that a window of this process is open, and calls `asked` with
    /// what it is asked, from threads of their own.
    pub fn open(
        directory: &RuntimeDir,
        asked: impl Fn(WindowRequest) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        directory.create()?;
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = directory
            .windows()
            .join(format!("{}-{number}.{SOCKET}", std::process::id()));
        // Under another name until it is listened on: whoever is told that
        // the socket appeared can connect to it.
        let aside = path.with_extension("new");
        let _ = std::fs::remove_file(&aside);
        let listener = UnixListener::bind(&aside)?;

        let listening = Arc::new(Listening::default());
        let (accepting, asked) = (Arc::clone(&listening), Arc::new(asked));
        thread::Builder::new()
            .name("gypaete-window-socket".to_owned())
            .spawn(move || accept(&listener, &accepting, &asked))?;
        let socket = Self { path, listening };
        std::fs::rename(&aside, &socket.path)?;
        Ok(socket)
    }
}

impl Drop for WindowSocket {
    fn drop(&mut self) {
        self.listening.over.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for connections, which then ends.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
        for stream in self.listening.connected.lock().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn accept<F>(listener: &UnixListener, listening: &Arc<Listening>, asked: &Arc<F>)
where
    F: Fn(WindowRequest) + Send + Sync + 'static,
{
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                log::warn!("the window can no longer be asked anything: {error}");
                return;
            }
        };
        let Ok(kept) = stream.try_clone() else {
            continue;
        };
        {
            // Under the lock: the window closes before this, and there is
            // nobody to listen to, or after, and it hangs up.
            let mut connected = listening.connected.lock();
            if listening.over.load(Ordering::SeqCst) {
                return;
            }
            connected.push(kept);
        }
        let asked = Arc::clone(asked);
        let reading = thread::Builder::new()
            .name("gypaete-window-asked".to_owned())
            .spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    match WindowRequest::from_line(&line) {
                        Some(request) => asked(request),
                        None => log::info!("the window does not know what {line:?} asks"),
                    }
                }
            });
        if let Err(error) = reading {
            log::warn!("what the window is asked cannot be read: {error}");
        }
    }
}

/// A window that is open, for whoever asks it something.
#[derive(Debug)]
pub struct WindowLink(UnixStream);

impl WindowLink {
    /// Connects to the window that listens on `socket`, and calls `gone`
    /// once it is no more.
    ///
    /// A window that did not end well leaves its socket, which refuses the
    /// connection: it is removed.
    pub fn connect(socket: &Path, gone: impl FnOnce() + Send + 'static) -> io::Result<Self> {
        let stream = UnixStream::connect(socket).inspect_err(|error| {
            if error.kind() == io::ErrorKind::ConnectionRefused {
                let _ = std::fs::remove_file(socket);
            }
        })?;
        let mut waiting = stream.try_clone()?;
        thread::Builder::new()
            .name("gypaete-window-link".to_owned())
            .spawn(move || {
                // A window says nothing: what ends the wait is its end.
                let mut said = [0; 64];
                loop {
                    match waiting.read(&mut said) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
                gone();
            })?;
        Ok(Self(stream))
    }

    pub fn ask(&self, request: &WindowRequest) -> io::Result<()> {
        (&self.0).write_all(request.to_line().as_bytes())
    }
}

impl Drop for WindowLink {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Whether a file that appeared in [`RuntimeDir::windows`] is the socket of
/// a window.
pub fn is_window_socket(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension == SOCKET)
}

/// The sockets of the windows there are, the one that was opened first
/// coming first. Some can be of windows that did not end well.
pub fn window_sockets(directory: &RuntimeDir) -> Vec<PathBuf> {
    let Ok(files) = std::fs::read_dir(directory.windows()) else {
        return Vec::new();
    };
    let mut sockets: Vec<_> = files
        .filter_map(Result::ok)
        .filter(|file| file.file_name().to_str().is_some_and(is_window_socket))
        .map(|file| {
            let since = file.metadata().and_then(|about| about.modified()).ok();
            (since, file.path())
        })
        .collect();
    sockets.sort();
    sockets.into_iter().map(|(_, socket)| socket).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(20);

    fn directory(name: &str) -> RuntimeDir {
        let path = std::env::temp_dir().join(format!("gyp-win-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        RuntimeDir::new(path)
    }

    #[test]
    fn what_a_window_is_asked_is_a_line() {
        for request in [
            WindowRequest::Hide,
            WindowRequest::Show(None),
            WindowRequest::Show(Some(SessionId::new("12"))),
        ] {
            let line = request.to_line();
            assert_eq!(WindowRequest::from_line(&line), Some(request), "{line:?}");
        }
        for unknown in ["", "dance", "hide 3"] {
            assert_eq!(WindowRequest::from_line(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn a_window_is_there_until_it_closes_and_does_what_it_is_asked() {
        let directory = directory("open");
        assert!(window_sockets(&directory).is_empty());
        let (sender, asked) = mpsc::channel();
        let window = WindowSocket::open(&directory, move |request| {
            let _ = sender.send(request);
        })
        .expect("the window listens");
        let sockets = window_sockets(&directory);
        assert_eq!(sockets.len(), 1, "{sockets:?}");

        let (sender, gone) = mpsc::channel();
        let link = WindowLink::connect(&sockets[0], move || {
            let _ = sender.send(());
        })
        .expect("the window is there");
        let show = WindowRequest::Show(Some(SessionId::new("7")));
        link.ask(&show).expect("ask");
        link.ask(&WindowRequest::Hide).expect("ask");
        assert_eq!(asked.recv_timeout(PATIENCE), Ok(show));
        assert_eq!(asked.recv_timeout(PATIENCE), Ok(WindowRequest::Hide));
        assert!(gone.try_recv().is_err());

        drop(window);
        assert_eq!(gone.recv_timeout(PATIENCE), Ok(()));
        assert!(window_sockets(&directory).is_empty());
        let _ = std::fs::remove_dir_all(directory.path());
    }

    #[test]
    fn what_a_window_that_crashed_left_is_removed() {
        let directory = directory("crash");
        directory.create().expect("create");
        // Closed without being removed, as when a process is killed.
        let socket = directory.windows().join("1-0.sock");
        drop(UnixListener::bind(&socket).expect("listen"));
        assert_eq!(window_sockets(&directory), std::slice::from_ref(&socket));

        let link = WindowLink::connect(&socket, || {});
        assert!(link.is_err());
        assert!(!socket.exists());
        let _ = std::fs::remove_dir_all(directory.path());
    }
}
