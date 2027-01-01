//! `gypaete-link`: the other computers of the user (ADR 0050 and 0051).
//!
//! The only part of Gypaete with iroh, an asynchronous runtime and a
//! socket on the network. It runs on each computer that is paired: it lets
//! the paired computers in and joins their streams to the socket of the
//! daemon, and it gives each of them a socket that looks like the one of a
//! daemon, through which the clients of this computer reach it.
//!
//! It is also what `gypaete pair` and `gypaete computer` run, which ask the
//! link that runs, on a socket of the runtime directory.
//!
//! On a computer it is a program of its own, [`main`]. A phone has no
//! program beside its application: the link runs in the application itself
//! ([`PhoneLink`], ADR 0070), where it reaches computers and lets nobody in.

mod autostart;
mod book;
mod bridge;
mod code;
mod commands;
mod control;
mod git;
mod lines;
mod link;
mod nearby;
mod page;
mod pairing;
mod phone;
mod relay;
mod squeeze;
mod watch;

use std::sync::LazyLock;

use gypaete_proto::software;

pub use crate::commands::main;
pub use crate::phone::PhoneLink;

/// How this program names itself to the clients it refuses.
pub(crate) static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete-link"));
