//! The topics of a project (ADR 0066): what it works on for a while, one
//! small Markdown file each in `.gypaete/topics` of its repository, kept up
//! to date by agents and read by people.
//!
//! [`Topic`] is what one file says, and changes it without touching what it
//! was not asked to. [`Topics`] is the folder. [`Roadmap`] puts topics
//! together: what is missing before each, and what it opens the way to.
//! [`Decision`] and [`Record`] are what waits for its owner to decide.
//! [`Layout`] says where a picture of them has each one, and how it links
//! them. None of it knows of the daemon, of a window or of git: what is live
//! is not in these files, and is told to it.

mod decision;
mod folder;
pub mod layout;
mod request;
pub mod roadmap;
mod text;
mod trial;
mod words;

pub use crate::decision::{Decision, LINES_TOLD, RECORDS, Record, record_number};
pub use crate::folder::{
    DIRECTORY, Entry, Held, MOST_BYTES, Topics, TopicsError, is_name, name_of, name_of_file, on,
};
pub use crate::layout::Layout;
pub use crate::roadmap::{Known, Live, Roadmap, Standing, State};
pub use crate::text::{Draft, NoSuchStep, Problem, Step, Topic};
pub use crate::trial::Try;
pub use crate::words::{Kind, Stage, Unknown};
pub use request::first_request;
