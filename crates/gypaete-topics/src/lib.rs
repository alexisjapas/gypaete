//! The topics of a project (ADR 0066): what it works on for a while, one
//! small Markdown file each in `.gypaete/topics` of its repository, kept up
//! to date by agents and read by people.
//!
//! [`Topic`] is what one file says, and changes it without touching what it
//! was not asked to. [`Topics`] is the folder. Neither knows of the daemon,
//! of a window or of git: what is live is not in these files.

mod folder;
mod text;
mod words;

pub use crate::folder::{DIRECTORY, Entry, MOST_BYTES, Topics, TopicsError, is_name, name_of, on};
pub use crate::text::{Draft, NoSuchStep, Problem, Step, Topic};
pub use crate::words::{Kind, Stage, Unknown};
