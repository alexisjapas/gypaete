//! The windows that are open, what they are asked and what they say: how the
//! icon of the notification area knows that there is one, hides it, leads it
//! to a session (ADR 0040), and tells the user what they are not looking at
//! there (ADR 0045).
//!
//! Each window listens on a socket of its own in a directory that all
//! watch. Being connected to it is what says that the window is there: the
//! kernel ends the connection with the window, however it ended.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use gypaete_proto::SessionId;
use gypaete_proto::local::RuntimeDir;
use parking_lot::Mutex;

use crate::notices::Subject;

/// What the name of the socket of a window ends with. One that is not
/// listened on yet has another.
const SOCKET: &str = "sock";

const HIDE: &str = "hide";
const SHOW: &str = "show";
/// What the icon says of itself: it tells the user what happens in the
/// sessions, and the window has not to.
const TELLS: &str = "tells";
const LOOKS: &str = "looks";
const TOLD: &str = "told";
const SHOWS_QUESTIONS_OF: &str = "shows-questions-of";

/// How long a window that was just met is given to say what is looked at in
/// it, which it does at once. One of a build that does not know how never
/// does.
const GREETING: Duration = Duration::from_secs(1);

/// How long a window waits for an icon that does not read what it is told,
/// before it hangs up on it: this is on the way of what is drawn.
const UNREAD: Duration = Duration::from_millis(100);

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

/// What a window says to an icon that tells the user what happens. Each is a
/// line of text: an icon that does not know one leaves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowWord {
    /// The window told the user this, while no icon did.
    Told(SessionId, Subject),
    /// The session its user is looking at now, if any. The first one comes
    /// after everything the window told.
    LooksAt(Option<SessionId>),
    /// The sessions whose questions its user is shown in the window as they
    /// are asked, all of them each time: no icon has to tell of those.
    ShowsQuestionsOf(Vec<SessionId>),
}

impl WindowWord {
    fn to_line(&self) -> String {
        match self {
            Self::Told(session, subject) => format!("{TOLD} {session} {}\n", subject.to_words()),
            Self::ShowsQuestionsOf(sessions) => {
                let mut line = SHOWS_QUESTIONS_OF.to_owned();
                for session in sessions {
                    line.push_str(&format!(" {session}"));
                }
                line + "\n"
            }
            Self::LooksAt(None) => format!("{LOOKS}\n"),
            Self::LooksAt(Some(session)) => format!("{LOOKS} {session}\n"),
        }
    }

    fn from_line(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        match words.next()? {
            TOLD => {
                let session = SessionId::new(words.next()?);
                Some(Self::Told(session, Subject::from_words(&mut words)?))
            }
            SHOWS_QUESTIONS_OF => Some(Self::ShowsQuestionsOf(words.map(SessionId::new).collect())),
            LOOKS => Some(Self::LooksAt(words.next().map(SessionId::new))),
            _ => None,
        }
    }
}

/// Says that a window is open, for as long as this lives.
#[derive(Debug)]
pub struct WindowSocket {
    path: PathBuf,
    listening: Arc<Mutex<Listening>>,
}

#[derive(Debug, Default)]
struct Listening {
    over: bool,
    /// Those that are connected, to talk to them and to hang up on them
    /// when the window closes.
    connected: Vec<Connected>,
    /// How many ever were.
    met: u64,
    /// The session the user is looking at in the window.
    looks_at: Option<SessionId>,
    /// Those whose questions the window shows.
    shows_questions_of: Vec<SessionId>,
    /// What the window told the user since no icon does.
    told: Vec<(SessionId, Subject)>,
}

impl Listening {
    /// Says something to the icon, if one tells the user what happens.
    fn say(&mut self, word: &WindowWord) {
        let line = word.to_line();
        self.connected.retain(|icon| !icon.tells || icon.say(&line));
    }
}

#[derive(Debug)]
struct Connected {
    number: u64,
    stream: UnixStream,
    /// It said that it tells the user what happens.
    tells: bool,
}

impl Connected {
    fn say(&self, lines: &str) -> bool {
        let said = (&self.stream).write_all(lines.as_bytes());
        if let Err(error) = &said {
            log::info!("an icon does not hear the window any more: {error}");
            // Its thread ends with it.
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        said.is_ok()
    }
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

        let listening = Arc::new(Mutex::new(Listening::default()));
        let (accepting, asked) = (Arc::clone(&listening), Arc::new(asked));
        thread::Builder::new()
            .name("gypaete-window-socket".to_owned())
            .spawn(move || accept(&listener, &accepting, &asked))?;
        let socket = Self { path, listening };
        std::fs::rename(&aside, &socket.path)?;
        Ok(socket)
    }

    /// Notes the session the user is looking at in the window, or that they
    /// look at none, and says it to the icon when it changed.
    pub fn looks_at(&self, session: Option<&SessionId>) {
        let mut listening = self.listening.lock();
        if listening.looks_at.as_ref() == session {
            return;
        }
        listening.looks_at = session.cloned();
        listening.say(&WindowWord::LooksAt(session.cloned()));
    }

    /// Notes the sessions whose questions the user is shown in the window as
    /// they are asked, and says it to the icon when it changed.
    pub fn shows_questions_of(&self, sessions: &[SessionId]) {
        let mut listening = self.listening.lock();
        if listening.shows_questions_of == sessions {
            return;
        }
        listening.shows_questions_of = sessions.to_vec();
        listening.say(&WindowWord::ShowsQuestionsOf(sessions.to_vec()));
    }

    /// Whether an icon tells the user this, so that the window has not to.
    /// When none does it is for the window to tell, and an icon that comes
    /// later is told that it was.
    pub fn leaves_to_the_icon(&self, session: &SessionId, subject: &Subject) -> bool {
        let mut listening = self.listening.lock();
        if listening.connected.iter().any(|icon| icon.tells) {
            return true;
        }
        // What was told of the status of a session before is over.
        let is_status = |subject: &Subject| matches!(subject, Subject::Status(_));
        listening
            .told
            .retain(|(of, about)| of != session || !(is_status(about) && is_status(subject)));
        listening.told.push((session.clone(), subject.clone()));
        false
    }
}

impl Drop for WindowSocket {
    fn drop(&mut self) {
        self.listening.lock().over = true;
        // Wakes the thread that waits for connections, which then ends.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
        for icon in self.listening.lock().connected.drain(..) {
            let _ = icon.stream.shutdown(Shutdown::Both);
        }
    }
}

fn accept<F>(listener: &UnixListener, listening: &Arc<Mutex<Listening>>, asked: &Arc<F>)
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
        let kept = stream
            .set_write_timeout(Some(UNREAD))
            .and_then(|()| stream.try_clone());
        let Ok(kept) = kept else {
            continue;
        };
        let number = {
            // Under the lock: the window closes before this, and there is
            // nobody to listen to, or after, and it hangs up.
            let mut listening = listening.lock();
            if listening.over {
                return;
            }
            listening.met += 1;
            let number = listening.met;
            listening.connected.push(Connected {
                number,
                stream: kept,
                tells: false,
            });
            number
        };
        let (asked, read) = (Arc::clone(asked), Arc::clone(listening));
        let reading = thread::Builder::new()
            .name("gypaete-window-asked".to_owned())
            .spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.trim() == TELLS {
                        it_tells(&read, number);
                        continue;
                    }
                    match WindowRequest::from_line(&line) {
                        Some(request) => asked(request),
                        None => log::info!("the window does not know what {line:?} asks"),
                    }
                }
                read.lock().connected.retain(|icon| icon.number != number);
            });
        if let Err(error) = reading {
            log::warn!("what the window is asked cannot be read: {error}");
            listening
                .lock()
                .connected
                .retain(|icon| icon.number != number);
        }
    }
}

/// An icon says that it tells the user what happens. It is told what the
/// window told until now, and what is looked at: from here on the window
/// tells nothing, and nothing is told twice or left out in between.
fn it_tells(listening: &Mutex<Listening>, number: u64) {
    let mut listening = listening.lock();
    let listening = &mut *listening;
    let Some(icon) = listening
        .connected
        .iter_mut()
        .find(|icon| icon.number == number)
    else {
        return;
    };
    let told = listening.told.iter().cloned();
    let greeting: String = told
        .map(|(session, subject)| WindowWord::Told(session, subject))
        .chain([
            WindowWord::ShowsQuestionsOf(listening.shows_questions_of.clone()),
            // Last: it ends the greeting.
            WindowWord::LooksAt(listening.looks_at.clone()),
        ])
        .map(|word| word.to_line())
        .collect();
    icon.tells = icon.say(&greeting);
    if icon.tells {
        listening.told.clear();
    }
}

/// A window that is open, for the icon that asks it something and tells its
/// user what they are not looking at there.
#[derive(Debug)]
pub struct WindowLink(UnixStream);

impl WindowLink {
    /// Connects to the window that listens on `socket`, and leaves it
    /// nothing to tell the user. Returns what it said at once, which ends
    /// with what is looked at in it; nothing for a window that does not know
    /// how to say it, and that goes on telling the user by itself.
    ///
    /// Calls `said` with what it says from then on, and `gone` once it is
    /// no more, from a thread of its own.
    ///
    /// A window that did not end well leaves its socket, which refuses the
    /// connection: it is removed.
    pub fn connect(
        socket: &Path,
        said: impl Fn(WindowWord) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> io::Result<(Self, Vec<WindowWord>)> {
        let stream = UnixStream::connect(socket).inspect_err(|error| {
            if error.kind() == io::ErrorKind::ConnectionRefused {
                let _ = std::fs::remove_file(socket);
            }
        })?;
        (&stream).write_all(format!("{TELLS}\n").as_bytes())?;

        stream.set_read_timeout(Some(GREETING))?;
        let mut lines = BufReader::new(stream.try_clone()?).lines();
        let mut greeting = Vec::new();
        while !matches!(greeting.last(), Some(WindowWord::LooksAt(_))) {
            let Some(Ok(line)) = lines.next() else {
                greeting.clear();
                break;
            };
            greeting.extend(WindowWord::from_line(&line));
        }
        stream.set_read_timeout(None)?;

        thread::Builder::new()
            .name("gypaete-window-link".to_owned())
            .spawn(move || {
                // Ends with the window.
                for line in lines.map_while(Result::ok) {
                    match WindowWord::from_line(&line) {
                        Some(word) => said(word),
                        None => log::info!("not known what a window means by {line:?}"),
                    }
                }
                gone();
            })?;
        Ok((Self(stream), greeting))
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
        let (link, _) = WindowLink::connect(
            &sockets[0],
            |_| {},
            move || {
                let _ = sender.send(());
            },
        )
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
    fn what_a_window_says_is_a_line() {
        let session = || SessionId::new("12");
        for word in [
            WindowWord::LooksAt(None),
            WindowWord::LooksAt(Some(session())),
            WindowWord::ShowsQuestionsOf(Vec::new()),
            WindowWord::ShowsQuestionsOf(vec![session(), SessionId::new("9")]),
            WindowWord::Told(session(), Subject::Status(1_700)),
            WindowWord::Told(session(), Subject::Proposal(4)),
        ] {
            let line = word.to_line();
            assert_eq!(WindowWord::from_line(&line), Some(word), "{line:?}");
        }
        for unknown in ["", "sings", "told", "told 12", "told 12 song 4"] {
            assert_eq!(WindowWord::from_line(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn a_window_leaves_what_there_is_to_tell_to_the_icon_that_is_there() {
        let directory = directory("tells");
        let window = WindowSocket::open(&directory, |_| {}).expect("the window listens");
        let socket = window_sockets(&directory).remove(0);
        let [one, two] = ["1", "2"].map(SessionId::new);

        // Alone, it is for the window to tell.
        assert!(!window.leaves_to_the_icon(&one, &Subject::Status(10)));
        assert!(!window.leaves_to_the_icon(&one, &Subject::Proposal(5)));
        assert!(!window.leaves_to_the_icon(&two, &Subject::Status(20)));
        assert!(!window.leaves_to_the_icon(&one, &Subject::Status(30)));
        window.looks_at(Some(&two));

        // An icon comes: it is told what was, the last of each session, and
        // what is looked at. The rest is for it to tell.
        let (sender, said) = mpsc::channel();
        let (gone, ended) = mpsc::channel();
        let connect = |sender: mpsc::Sender<WindowWord>, gone: mpsc::Sender<()>| {
            WindowLink::connect(
                &socket,
                move |word| {
                    let _ = sender.send(word);
                },
                move || {
                    let _ = gone.send(());
                },
            )
            .expect("the window is there")
        };
        let (icon, greeting) = connect(sender.clone(), gone.clone());
        assert_eq!(
            greeting,
            [
                WindowWord::Told(one.clone(), Subject::Proposal(5)),
                WindowWord::Told(two.clone(), Subject::Status(20)),
                WindowWord::Told(one.clone(), Subject::Status(30)),
                WindowWord::ShowsQuestionsOf(Vec::new()),
                WindowWord::LooksAt(Some(two.clone())),
            ]
        );
        assert!(window.leaves_to_the_icon(&one, &Subject::Status(40)));

        // What is looked at is said when it changes, and only then.
        window.looks_at(Some(&two));
        window.looks_at(None);
        window.looks_at(Some(&one));
        assert_eq!(said.recv_timeout(PATIENCE), Ok(WindowWord::LooksAt(None)));
        assert_eq!(
            said.recv_timeout(PATIENCE),
            Ok(WindowWord::LooksAt(Some(one.clone())))
        );

        // The icon goes: the window tells again, and the next icon is told
        // of that alone.
        drop(icon);
        ended.recv_timeout(PATIENCE).expect("the link ended");
        let deadline = std::time::Instant::now() + PATIENCE;
        while window.leaves_to_the_icon(&two, &Subject::Status(50)) {
            assert!(std::time::Instant::now() < deadline, "the icon left");
            thread::yield_now();
        }
        let (_icon, greeting) = connect(sender, gone);
        assert_eq!(
            greeting,
            [
                WindowWord::Told(two, Subject::Status(50)),
                WindowWord::ShowsQuestionsOf(Vec::new()),
                WindowWord::LooksAt(Some(one)),
            ]
        );
        drop(window);
        let _ = std::fs::remove_dir_all(directory.path());
    }

    #[test]
    fn a_window_that_does_not_say_what_is_looked_at_is_still_met() {
        let directory = directory("silent");
        directory.create().expect("create");
        // As a window built before it could say it: it reads, and leaves
        // what it does not know.
        let socket = directory.windows().join("1-0.sock");
        let listener = UnixListener::bind(&socket).expect("listen");
        let window = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("an icon");
            let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
            [lines.next(), lines.next()]
        });
        let (link, greeting) =
            WindowLink::connect(&socket, |_| {}, || {}).expect("the window is there");
        assert_eq!(greeting, []);
        link.ask(&WindowRequest::Hide).expect("ask");
        let asked = window.join().expect("the window read");
        assert_eq!(asked, [Some(TELLS.to_owned()), Some(HIDE.to_owned())]);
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

        let link = WindowLink::connect(&socket, |_| {}, || {});
        assert!(link.is_err());
        assert!(!socket.exists());
        let _ = std::fs::remove_dir_all(directory.path());
    }
}
