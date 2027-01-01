//! The terminal `gypaete` is run in: raw mode, its size, and the signals
//! that concern it. The system calls and the signal handling come from
//! `rustix` and `signal-hook`, which nothing else in the program names.

use std::io::{self, IsTerminal as _};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;

use gypaete_term::GridSize;
use rustix::termios::{self, OptionalActions, Termios};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGWINCH};
use signal_hook::iterator::Signals;

/// Whether both ends of the conversation with the user are a terminal.
pub(crate) fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// The input of this program for another one that it runs before the agent:
/// only if it is what someone types. An agent that runs without its terminal
/// is told everything there, and what is for it is not to be read by others.
pub(crate) fn only_if_typed() -> Stdio {
    if io::stdin().is_terminal() {
        Stdio::inherit()
    } else {
        Stdio::null()
    }
}

/// The size of the terminal, in cells, and of one cell in pixels where the
/// terminal tells; `None` when standard output is not a terminal.
pub(crate) fn size() -> Option<(GridSize, (u16, u16))> {
    let size = termios::tcgetwinsize(io::stdout()).ok()?;
    if size.ws_col == 0 || size.ws_row == 0 {
        return None;
    }
    let cell = (size.ws_xpixel / size.ws_col, size.ws_ypixel / size.ws_row);
    Some((GridSize::new(size.ws_col, size.ws_row), cell))
}

/// The terminal in raw mode: keys arrive as they are typed, unechoed, and
/// none of them is turned into a signal. Dropping it restores the terminal.
pub(crate) struct RawMode {
    original: Termios,
}

impl RawMode {
    pub(crate) fn enter() -> io::Result<Self> {
        let original = termios::tcgetattr(io::stdin())?;
        let mut raw = original.clone();
        raw.make_raw();
        termios::tcsetattr(io::stdin(), OptionalActions::Flush, &raw)?;
        Ok(Self { original })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), OptionalActions::Drain, &self.original);
    }
}

/// Makes this program outlive the keys that a terminal turns into a signal
/// for all that runs in its foreground, Ctrl+C and Ctrl+\: they are meant
/// for the program this one waits for, whose end it has to report.
///
/// It holds until this program becomes another one: what is caught is back
/// to what it was across `exec`, unlike what is ignored, so the program
/// that follows ends on these keys as any other does.
pub(crate) fn outlive_interrupts() -> io::Result<()> {
    for signal in [SIGINT, SIGQUIT] {
        // Nobody reads the flag: catching the signal is the point.
        signal_hook::flag::register(signal, Arc::new(AtomicBool::new(false)))?;
    }
    Ok(())
}

/// Calls `on_end` on a thread of its own when this program is asked to
/// end, which it then no longer does by itself: for the host of a session,
/// which has the screen of its terminal to keep first, and for the daemon,
/// which has what it knows of its sessions to write.
pub(crate) fn on_termination(on_end: impl Fn() + Send + 'static) -> io::Result<()> {
    let mut signals = Signals::new([SIGTERM, SIGHUP, SIGINT])?;
    thread::Builder::new()
        .name("gypaete-signals".to_owned())
        .spawn(move || {
            for _ in signals.forever() {
                on_end();
            }
        })?;
    Ok(())
}

/// What the system tells a program about its terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    /// The terminal has a new size.
    Resized,
    /// The program is asked to end, or its terminal is gone.
    Terminate,
}

/// Calls `on_signal` on a thread of its own, from now on, each time one of
/// these signals arrives. Asked to end, the program no longer ends by
/// itself: whoever listens has a terminal to restore first.
pub(crate) fn watch_signals(on_signal: impl Fn(Signal) + Send + 'static) -> io::Result<()> {
    let mut signals = Signals::new([SIGWINCH, SIGTERM, SIGHUP, SIGINT])?;
    thread::Builder::new()
        .name("gypaete-signals".to_owned())
        .spawn(move || {
            for signal in signals.forever() {
                on_signal(if signal == SIGWINCH {
                    Signal::Resized
                } else {
                    Signal::Terminate
                });
            }
        })?;
    Ok(())
}
