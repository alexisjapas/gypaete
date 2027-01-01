//! `gypaete attach`: a session shown in the terminal the command runs in.

use std::io::{self, Read as _, Write as _};
use std::sync::mpsc::{self, Sender};
use std::thread;

use gypaete_client::{Client, Exit, RemoteEvent, RemoteTerminal, SessionId};
use gypaete_term::Snapshot;

use crate::render::{self, Renderer};
use crate::tty::{self, RawMode, Signal};

/// Typed to detach: Ctrl+\, which no program expects as input since
/// terminals turn it into a signal.
const DETACH_KEY: u8 = 0x1c;

/// How an attachment ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The user detached; the session goes on.
    Detached,
    /// The program of the session exited; the session is still listed.
    Exited(Exit),
    /// The session was stopped, with everything else or on its own: it is
    /// still listed, and can be started again.
    Stopped,
    /// The session was closed, from here or from another client.
    Closed,
    /// The connection to the daemon was lost; the session may go on.
    Disconnected,
    /// This program was asked to end, or lost its terminal.
    Terminated,
}

enum Event {
    Remote(RemoteEvent),
    Typed(Vec<u8>),
    /// Standard input ended.
    NoInput,
    Signal(Signal),
}

/// The outer terminal while a session is drawn on it. Dropping it gives the
/// terminal back, whichever way the attachment ends.
struct Outer {
    renderer: Renderer,
    out: Vec<u8>,
    _raw: RawMode,
}

impl Outer {
    fn enter() -> Result<Self, String> {
        let (size, _) = tty::size().ok_or("cannot read the size of the terminal")?;
        let raw = RawMode::enter()
            .map_err(|error| format!("cannot put the terminal in raw mode: {error}"))?;
        let mut outer = Self {
            renderer: Renderer::new(size),
            out: Vec::new(),
            _raw: raw,
        };
        Renderer::enter(&mut outer.out);
        outer.flush()?;
        Ok(outer)
    }

    fn draw(&mut self, screen: &Snapshot) -> Result<(), String> {
        self.renderer.draw(screen, &mut self.out);
        self.flush()
    }

    /// Writes what was prepared. A terminal that is slow to take it slows
    /// the whole loop down, which is the point: the next frame is asked for
    /// once this one is out.
    fn flush(&mut self) -> Result<(), String> {
        let mut stdout = io::stdout().lock();
        let written = stdout.write_all(&self.out).and_then(|()| stdout.flush());
        self.out.clear();
        written.map_err(|error| format!("cannot write to the terminal: {error}"))
    }
}

impl Drop for Outer {
    fn drop(&mut self) {
        self.out.clear();
        self.renderer.leave(&mut self.out);
        let _ = self.flush();
    }
}

/// Shows a session until the user detaches or the session ends.
pub(crate) fn attach(client: &Client, session: &SessionId) -> Result<Ending, String> {
    if !tty::is_interactive() {
        return Err("attaching needs a terminal on standard input and output".to_owned());
    }

    let (sender, events) = mpsc::channel();
    let terminal = {
        let sender = sender.clone();
        client
            .attach(session, move |event| {
                let _ = sender.send(Event::Remote(event));
            })
            .map_err(|error| error.to_string())?
    };
    if terminal.is_conversation() {
        return Err(format!(
            "the agent of session {session} runs without its terminal: the window shows its \
             conversation, and can have it go on in a terminal"
        ));
    }
    {
        let sender = sender.clone();
        tty::watch_signals(move |signal| {
            let _ = sender.send(Event::Signal(signal));
        })
        .map_err(|error| format!("cannot listen to signals: {error}"))?;
    }

    let mut outer = Outer::enter()?;
    read_input(sender);
    fit(&terminal);
    show_title(&terminal, &terminal.info().title, &mut outer)?;

    let mut screen = Snapshot::default();
    let mut exited = terminal.info().exit;
    if let Some(exit) = exited {
        outer.renderer.set_notice(exit_notice(exit));
    }

    loop {
        // Every wait is for something to happen; nothing is looked at on a
        // timer.
        let Ok(event) = events.recv() else {
            return Ok(Ending::Disconnected);
        };
        match event {
            Event::Remote(RemoteEvent::Screen) => {
                terminal.snapshot(&mut screen);
                outer.draw(&screen)?;
            }
            Event::Remote(RemoteEvent::Conversation) => {}
            Event::Remote(RemoteEvent::Title(title)) => show_title(&terminal, &title, &mut outer)?,
            Event::Remote(RemoteEvent::Bell) => {
                outer.out.push(0x07);
                outer.flush()?;
            }
            Event::Remote(RemoteEvent::ClipboardStore(text)) => {
                render::clipboard(&text, &mut outer.out);
                outer.flush()?;
            }
            Event::Remote(RemoteEvent::Exited(exit)) => {
                exited = Some(exit);
                outer.renderer.set_notice(exit_notice(exit));
                terminal.snapshot(&mut screen);
                outer.draw(&screen)?;
            }
            Event::Remote(RemoteEvent::Stopped) => return Ok(Ending::Stopped),
            Event::Remote(RemoteEvent::Closed) => return Ok(Ending::Closed),
            Event::Remote(RemoteEvent::Disconnected) => return Ok(Ending::Disconnected),
            Event::Typed(bytes) => {
                // Nothing reads what is typed once the program is gone: any
                // key means the user has seen its last screen.
                if let Some(exit) = exited {
                    return Ok(Ending::Exited(exit));
                }
                if !is_report(&bytes) && bytes.first() != Some(&DETACH_KEY) {
                    terminal.take();
                }
                match bytes.iter().position(|byte| *byte == DETACH_KEY) {
                    Some(at) => {
                        terminal.send_input(bytes[..at].to_vec());
                        return Ok(Ending::Detached);
                    }
                    None => terminal.send_input(bytes),
                }
            }
            Event::NoInput | Event::Signal(Signal::Terminate) => return Ok(Ending::Terminated),
            Event::Signal(Signal::Resized) => {
                if let Some((size, _)) = tty::size() {
                    outer.renderer.set_outer(size);
                }
                fit(&terminal);
                // The outer terminal may have rearranged what it showed.
                outer.draw(&screen)?;
            }
        }
    }
}

/// Whether the outer terminal said this by itself, for a program that asked
/// to be told of the mouse and of the focus: it is not what the user typed.
fn is_report(bytes: &[u8]) -> bool {
    [b"\x1b[<", b"\x1b[M", b"\x1b[I", b"\x1b[O"]
        .iter()
        .any(|start| bytes.starts_with(*start))
}

/// Gives the session the size of the outer terminal, unless it is used from
/// another window.
fn fit(terminal: &RemoteTerminal) {
    if let Some((size, cell_pixels)) = tty::size() {
        terminal.resize(size, cell_pixels);
    }
}

fn show_title(terminal: &RemoteTerminal, title: &str, outer: &mut Outer) -> Result<(), String> {
    if title.is_empty() {
        let fallback = format!("gypaete: session {}", terminal.session());
        render::title(&fallback, &mut outer.out);
    } else {
        render::title(title, &mut outer.out);
    }
    outer.flush()
}

fn exit_notice(exit: Exit) -> String {
    format!(" [{}; press a key to leave] ", describe_exit(exit))
}

pub(crate) fn describe_exit(exit: Exit) -> String {
    match exit.code {
        Some(code) => format!("the program exited with status {code}"),
        None => "the program exited".to_owned(),
    }
}

/// Passes on what the user types, from a thread that lives as long as the
/// process: a read from a terminal cannot be interrupted.
fn read_input(events: Sender<Event>) {
    let spawned = thread::Builder::new()
        .name("gypaete-input".to_owned())
        .spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buffer = [0; 4096];
            loop {
                let event = match stdin.read(&mut buffer) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(0) | Err(_) => Event::NoInput,
                    Ok(read) => Event::Typed(buffer[..read].to_vec()),
                };
                let done = matches!(event, Event::NoInput);
                if events.send(event).is_err() || done {
                    return;
                }
            }
        });
    if let Err(error) = spawned {
        log::error!("cannot read what is typed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_terminal_reports_is_not_typed() {
        // The pointer moved, a button went down in the older encoding, and
        // the focus came and went.
        for report in ["\x1b[<35;10;4M", "\x1b[M !!", "\x1b[I", "\x1b[O"] {
            assert!(is_report(report.as_bytes()), "{report:?}");
        }
        for typed in [
            "a",
            "\r",
            "\x1b",
            "\x1b[A",
            "\x1bOP",
            "\x1b[200~pasted\x1b[201~",
        ] {
            assert!(!is_report(typed.as_bytes()), "{typed:?}");
        }
    }
}
