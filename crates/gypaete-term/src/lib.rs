//! UI-agnostic terminal core for Gypaete.
//!
//! The crate is split along the boundary the architecture needs later
//! (see `docs/architecture.md`): the pseudo-terminal and the emulation are
//! independent, because the process that owns the pseudo-terminal (the session
//! host) will not be the process that interprets its output (the daemon).
//!
//! - [`pty`] spawns a program attached to a pseudo-terminal.
//! - [`Emulator`] turns the program's output into a grid of cells and exposes
//!   it as a [`Snapshot`] made of plain data, with no emulator type leaking
//!   out. A client only ever needs a `Snapshot` to draw a terminal.
//! - [`input`] encodes keys and pasted text into the bytes a program expects.
//! - [`Selection`] is what a user selected on a snapshot, and the text of it.
//! - [`Terminal`] glues the three together for an in-process terminal.

mod color;
mod emulator;
pub mod input;
pub mod pty;
mod scheme;
mod selection;
mod snapshot;
mod terminal;

pub use color::{Palette, Rgb};
pub use emulator::{Emulator, EmulatorConfig, EmulatorEvent};
pub use selection::{Pointed, Selection, Unit};
pub use snapshot::{Cell, CellFlags, Cursor, CursorShape, GridSize, Modes, Snapshot};
pub use terminal::{Terminal, TerminalConfig, TerminalError, TerminalEvent};
