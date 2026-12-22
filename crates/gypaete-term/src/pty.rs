//! Spawning a program attached to a pseudo-terminal.
//!
//! A pseudo-terminal (PTY) is the pair of kernel devices that makes a program
//! believe it talks to a real terminal: the program holds one end, we hold
//! the other (the "master") and read its output, write its input and tell it
//! the window size. `portable-pty` hides the differences between Unix and
//! Windows (ADR 0005).

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::snapshot::GridSize;

/// What to run in the pseudo-terminal.
#[derive(Clone, Debug, Default)]
pub struct Command {
    /// Program to run; `None` runs the user's login shell.
    pub program: Option<OsString>,
    pub args: Vec<OsString>,
    /// Working directory; `None` inherits ours.
    pub cwd: Option<PathBuf>,
    /// Variables added to the inherited environment.
    pub env: Vec<(OsString, OsString)>,
}

impl Command {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: Some(program.into()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("failed to open a pseudo-terminal")]
    Open(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("program not found: {program:?}")]
    NotFound { program: OsString },
    #[error("failed to start {program:?}")]
    Spawn {
        program: OsString,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("failed to access the pseudo-terminal")]
    Io(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// A running program and the master end of its pseudo-terminal.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl fmt::Debug for Pty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pty")
            .field("child", &self.child)
            .finish_non_exhaustive()
    }
}

impl Pty {
    /// Starts `command` in a new pseudo-terminal of the given size.
    pub fn spawn(
        command: &Command,
        size: GridSize,
        cell_pixels: (u16, u16),
    ) -> Result<Self, PtyError> {
        let pair = native_pty_system()
            .openpty(pty_size(size, cell_pixels))
            .map_err(|error| PtyError::Open(error.into()))?;

        let mut builder = match &command.program {
            Some(program) => CommandBuilder::new(program),
            None => CommandBuilder::new_default_prog(),
        };
        builder.args(&command.args);
        // Without an explicit directory, `portable-pty` starts the program in
        // the home directory. Starting where we are is what a terminal does,
        // and what an agent launched from a project needs.
        match &command.cwd {
            Some(cwd) => builder.cwd(cwd),
            None => {
                if let Ok(cwd) = std::env::current_dir() {
                    builder.cwd(cwd);
                }
            }
        }
        // What the emulator implements: xterm sequences, 24-bit color.
        builder.env("TERM", "xterm-256color");
        builder.env("COLORTERM", "truecolor");
        for (key, value) in &command.env {
            builder.env(key, value);
        }

        let child = pair
            .slave
            .spawn_command(builder)
            .map_err(|error| match &command.program {
                Some(program) if !can_be_found(program) => PtyError::NotFound {
                    program: program.clone(),
                },
                program => PtyError::Spawn {
                    program: program
                        .clone()
                        .unwrap_or_else(|| OsString::from("the default shell")),
                    source: error.into(),
                },
            })?;

        // `pair.slave` is dropped here: the child now holds the only handle
        // to that end, so its exit closes the terminal and our reader sees
        // the end of the stream instead of blocking forever.
        Ok(Self {
            master: pair.master,
            child,
        })
    }

    /// Returns a reader on the program's output. It blocks until output is
    /// available and ends when the program exits.
    pub fn reader(&self) -> Result<Box<dyn Read + Send>, PtyError> {
        self.master
            .try_clone_reader()
            .map_err(|error| PtyError::Io(error.into()))
    }

    /// Takes the writer to the program's input. Can only be taken once.
    pub fn take_writer(&self) -> Result<Box<dyn Write + Send>, PtyError> {
        self.master
            .take_writer()
            .map_err(|error| PtyError::Io(error.into()))
    }

    /// Tells the program its window changed size.
    pub fn resize(&self, size: GridSize, cell_pixels: (u16, u16)) -> Result<(), PtyError> {
        self.master
            .resize(pty_size(size, cell_pixels))
            .map_err(|error| PtyError::Io(error.into()))
    }

    /// Returns a handle that can terminate the program from another thread.
    pub fn killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        self.child.clone_killer()
    }

    /// Splits into the master end (kept for resizing) and the child (moved to
    /// whoever waits for its exit).
    pub(crate) fn into_parts(self) -> (Box<dyn MasterPty + Send>, Box<dyn Child + Send + Sync>) {
        (self.master, self.child)
    }
}

/// Whether `program` exists where a shell would look for it: at the path it
/// gives, or by name in a directory of `PATH`.
///
/// Only used to word the error of a program that failed to start, so it is
/// deliberately simple: it ignores permissions and Windows extensions.
fn can_be_found(program: &OsStr) -> bool {
    let program = Path::new(program);
    if program.components().count() > 1 {
        return program.exists();
    }
    std::env::var_os("PATH").is_some_and(|directories| {
        std::env::split_paths(&directories).any(|directory| directory.join(program).is_file())
    })
}

pub(crate) fn pty_size(size: GridSize, cell_pixels: (u16, u16)) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: size.cols.saturating_mul(cell_pixels.0),
        pixel_height: size.rows.saturating_mul(cell_pixels.1),
    }
}
