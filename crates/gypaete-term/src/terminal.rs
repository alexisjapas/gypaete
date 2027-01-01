//! An in-process terminal: a program in a pseudo-terminal plus its emulator.
//!
//! This is the glue used by the desktop prototype. In the target architecture
//! the same pieces live in different processes (see `docs/architecture.md`);
//! keeping them behind this one type is what will make that move local.

use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use parking_lot::Mutex;
use portable_pty::{Child, ChildKiller, MasterPty};

use crate::color::Palette;
use crate::emulator::{Emulator, EmulatorConfig, EmulatorEvent};
use crate::pty::{Command, Pty, PtyError};
use crate::snapshot::{GridSize, Modes, Snapshot};

/// Size of the buffer the program's output is read into. Large enough that a
/// burst of output is parsed in few lock acquisitions.
const READ_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub struct TerminalConfig {
    pub command: Command,
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
    pub emulator: EmulatorConfig,
    /// What the terminal shows before the program writes anything: what
    /// [`Emulator::contents`] gave of another terminal, which this one goes
    /// on from. Empty for a terminal that starts with nothing.
    pub contents: Vec<u8>,
}

/// Something the owner of a [`Terminal`] should react to. Events are
/// delivered on background threads: the callback must hand them over to the
/// owner's own thread and return quickly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The screen may have changed: take a new [`Snapshot`].
    Wakeup,
    /// The program set the window title, or reset it with `None`.
    Title(Option<String>),
    Bell,
    /// The program asked to copy this text to the clipboard.
    ClipboardStore(String),
    /// The program exited. `code` is `None` if a signal ended it, or if its
    /// status could not be read.
    Exited {
        code: Option<u32>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    #[error(transparent)]
    Pty(#[from] PtyError),
    #[error("failed to start a terminal thread")]
    Thread(#[source] std::io::Error),
}

type EventCallback = Arc<dyn Fn(TerminalEvent) + Send + Sync>;

/// A running program, its pseudo-terminal and its emulator.
///
/// Dropping the terminal hangs up on the program (`SIGHUP` on Unix), as
/// closing a terminal window does.
pub struct Terminal {
    emulator: Arc<Mutex<Emulator>>,
    /// What runs in it. `None` for a terminal that only shows something
    /// ([`Self::without_program`]).
    program: Option<Program>,
    input: Sender<Vec<u8>>,
    /// Last size sent to the program, to skip redundant resizes.
    size: Mutex<(GridSize, (u16, u16))>,
    process_id: Option<u32>,
}

struct Program {
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Terminal")
            .field("size", &self.size.lock().0)
            .finish_non_exhaustive()
    }
}

impl Terminal {
    /// Starts the program and the threads that serve it.
    pub fn spawn(
        config: TerminalConfig,
        on_event: impl Fn(TerminalEvent) + Send + Sync + 'static,
    ) -> Result<Self, TerminalError> {
        let size = config.size.at_least_min();
        let on_event: EventCallback = Arc::new(on_event);

        let pty = Pty::spawn(&config.command, size, config.cell_pixels)?;
        let reader = pty.reader()?;
        let writer = pty.take_writer()?;
        let killer = pty.killer();
        let (master, child) = pty.into_parts();
        let process_id = child.process_id();

        let mut emulator = Emulator::new(size, config.emulator);
        emulator.resize(size, config.cell_pixels);
        // Before anything the program writes is read. What these bytes ask
        // of a terminal is not done: none of it comes from the program,
        // which waits for no answer.
        if !config.contents.is_empty() {
            emulator.advance(&config.contents);
            emulator.take_events();
        }
        let emulator = Arc::new(Mutex::new(emulator));

        // Input goes through a thread: writing to a pseudo-terminal blocks
        // when the program is not reading, and that must never freeze a UI.
        let (input, input_receiver) = mpsc::channel::<Vec<u8>>();
        spawn_thread("gypaete-pty-writer", move || {
            write_loop(writer, &input_receiver);
        })?;

        let (sync_deadlines, sync_receiver) = mpsc::channel::<Instant>();
        {
            let emulator = Arc::clone(&emulator);
            let input = input.clone();
            let on_event = Arc::clone(&on_event);
            spawn_thread("gypaete-pty-sync", move || {
                sync_timeout_loop(&sync_receiver, &emulator, &input, &on_event);
            })?;
        }

        {
            let emulator = Arc::clone(&emulator);
            let input = input.clone();
            spawn_thread("gypaete-pty-reader", move || {
                read_loop(reader, &emulator, &input, &sync_deadlines, &on_event);
                on_event(TerminalEvent::Exited {
                    code: exit_code(child),
                });
            })?;
        }

        Ok(Self {
            emulator,
            program: Some(Program {
                master: Mutex::new(master),
                killer: Mutex::new(killer),
            }),
            input,
            size: Mutex::new((size, config.cell_pixels)),
            process_id,
        })
    }

    /// A terminal in which nothing runs: it shows what it is given with
    /// [`Self::show`], and what is typed in it goes nowhere.
    pub fn without_program(
        size: GridSize,
        cell_pixels: (u16, u16),
        config: EmulatorConfig,
    ) -> Self {
        let size = size.at_least_min();
        let mut emulator = Emulator::new(size, config);
        emulator.resize(size, cell_pixels);
        // Nobody receives: what is sent is dropped.
        let (input, _) = mpsc::channel();
        Self {
            emulator: Arc::new(Mutex::new(emulator)),
            program: None,
            input,
            size: Mutex::new((size, cell_pixels)),
            process_id: None,
        }
    }

    /// Shows `bytes` as if a program had written them. What they ask of a
    /// terminal is not done.
    pub fn show(&self, bytes: &[u8]) {
        let mut emulator = self.emulator.lock();
        emulator.advance(bytes);
        emulator.take_events();
    }

    /// Sends bytes to the program: what was typed, or a report it asked
    /// for. The view stays where it is: whoever shows it decides whether
    /// typing brings it back to the bottom of the history.
    pub fn send_input(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        // The writer thread only stops with the terminal: a failed send means
        // the program is gone, and there is nobody left to receive input.
        let _ = self.input.send(bytes);
    }

    /// Resizes the grid and tells the program. Does nothing if unchanged.
    pub fn resize(&self, size: GridSize, cell_pixels: (u16, u16)) {
        let size = size.at_least_min();
        let mut current = self.size.lock();
        if *current == (size, cell_pixels) {
            return;
        }
        *current = (size, cell_pixels);
        self.emulator.lock().resize(size, cell_pixels);
        if let Some(program) = &self.program {
            // Fails only once the program has exited: nothing to resize
            // then.
            let _ = program
                .master
                .lock()
                .resize(crate::pty::pty_size(size, cell_pixels));
        }
    }

    pub fn size(&self) -> GridSize {
        self.size.lock().0
    }

    /// Process identifier of the program, where the platform has one.
    pub fn process_id(&self) -> Option<u32> {
        self.process_id
    }

    /// Fills `out` with the visible screen, reusing its allocations.
    pub fn snapshot(&self, out: &mut Snapshot) {
        self.emulator.lock().snapshot(out);
    }

    pub fn modes(&self) -> Modes {
        self.emulator.lock().modes()
    }

    /// Resolves colors with `palette` from here on, and tells the program
    /// if it asked to be told.
    pub fn change_palette(&self, palette: Palette) {
        let told = self.emulator.lock().change_palette(palette);
        self.send_input(told.unwrap_or_default());
    }

    /// Runs `f` on the emulator while nothing else touches it, the output
    /// of the program included: for what takes several steps and must be
    /// one, such as reading the screen at several places of the history.
    /// The program is not read from meanwhile, so `f` must be short.
    pub fn with_emulator<R>(&self, f: impl FnOnce(&mut Emulator) -> R) -> R {
        f(&mut self.emulator.lock())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(program) = &self.program {
            // Already-exited programs make this fail, which is the goal
            // anyway.
            let _ = program.killer.lock().kill();
        }
    }
}

fn spawn_thread(name: &str, body: impl FnOnce() + Send + 'static) -> Result<(), TerminalError> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map(drop)
        .map_err(TerminalError::Thread)
}

/// Reads the program's output until it exits, feeding the emulator.
fn read_loop(
    mut reader: Box<dyn Read + Send>,
    emulator: &Mutex<Emulator>,
    input: &Sender<Vec<u8>>,
    sync_deadlines: &Sender<Instant>,
    on_event: &EventCallback,
) {
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    let mut announced_deadline = None;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            // Linux reports the program closing its end as an I/O error.
            Err(_) => break,
        };

        let (events, deadline) = {
            let mut emulator = emulator.lock();
            emulator.advance(&buffer[..read]);
            (emulator.take_events(), emulator.sync_deadline())
        };
        dispatch(events, input, on_event);

        if deadline != announced_deadline {
            announced_deadline = deadline;
            if let Some(deadline) = deadline {
                let _ = sync_deadlines.send(deadline);
            }
        }
        on_event(TerminalEvent::Wakeup);
    }
}

/// Writes queued input to the program until the terminal is dropped.
fn write_loop(mut writer: Box<dyn Write + Send>, input: &Receiver<Vec<u8>>) {
    while let Ok(bytes) = input.recv() {
        if writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_err()
        {
            // The program is gone: drain so senders never block or grow.
            while input.recv().is_ok() {}
            return;
        }
    }
}

/// Ends synchronized updates the program left open (see
/// [`Emulator::end_expired_sync`]). The reader cannot do it: it is blocked
/// waiting for output that, in this very case, does not come.
fn sync_timeout_loop(
    deadlines: &Receiver<Instant>,
    emulator: &Mutex<Emulator>,
    input: &Sender<Vec<u8>>,
    on_event: &EventCallback,
) {
    while let Ok(deadline) = deadlines.recv() {
        thread::sleep(deadline.saturating_duration_since(Instant::now()));
        let events = {
            let mut emulator = emulator.lock();
            if !emulator.end_expired_sync(Instant::now()) {
                continue;
            }
            emulator.take_events()
        };
        dispatch(events, input, on_event);
        on_event(TerminalEvent::Wakeup);
    }
}

fn dispatch(events: Vec<EmulatorEvent>, input: &Sender<Vec<u8>>, on_event: &EventCallback) {
    for event in events {
        match event {
            EmulatorEvent::Reply(bytes) => {
                let _ = input.send(bytes);
            }
            EmulatorEvent::Title(title) => on_event(TerminalEvent::Title(title)),
            EmulatorEvent::Bell => on_event(TerminalEvent::Bell),
            EmulatorEvent::ClipboardStore(text) => on_event(TerminalEvent::ClipboardStore(text)),
        }
    }
}

fn exit_code(mut child: Box<dyn Child + Send + Sync>) -> Option<u32> {
    // `portable-pty` says 1 of a program that a signal ended, which is what
    // a program that failed says of itself.
    let status = child.wait().ok()?;
    status.signal().is_none().then(|| status.exit_code())
}
