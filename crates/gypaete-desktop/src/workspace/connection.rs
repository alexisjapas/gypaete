//! The connection to the daemon: how it is made, what the window learns
//! from it, and how it is made again when the daemon goes away or is
//! replaced.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use gpui::{Context, Window, prelude::*};
use gypaete_client::{
    Client, ClientError, ClientEvent, RepositoryInfo, RuntimeDir, SessionId, SessionInfo,
    WorktreeInfo, replace_daemon, software,
};

use super::together::Groups;
use super::{Said, Workspace};
use crate::computers::{Computer, computer_of};
use crate::{describe, places, theme};

/// How this program names itself to a daemon.
pub(super) static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete-desktop"));

/// How to reach the daemon.
#[derive(Clone, Debug)]
pub(crate) struct Connector {
    pub(crate) runtime_dir: RuntimeDir,
    /// The `gypaete` program that goes with this window. The daemon that
    /// runs is compared with it: one of another build may not know what
    /// this window asks.
    pub(crate) daemon_program: Option<PathBuf>,
    /// Whether a daemon is started with that program when none is running.
    /// Not in tests, which start theirs.
    pub(crate) starts_daemon: bool,
    /// How the window opens again as another build, when its own was
    /// replaced. `None` for a window that stays as it is.
    pub(crate) reopen: Option<Reopen>,
    /// Where the programs of agents are looked for, as `PATH` lists
    /// directories. `None` for where the programs of the sessions this
    /// window starts are looked for: an agent is installed if it can be
    /// started from here. The tests say where, so that they find no agent
    /// but their own.
    pub(crate) agents_path: Option<String>,
    /// The program that writes what is said in this window.
    pub(crate) voice_program: PathBuf,
}

/// Opens the window again, on a session, as the build that is now where
/// this window was started from. Says whether it did: not when no other
/// build is there, and this window is then the one to stay.
#[derive(Clone)]
pub(crate) struct Reopen(Arc<Opener>);

type Opener = dyn Fn(Option<&SessionId>) -> bool + Send + Sync;

impl Reopen {
    pub(crate) fn new(open: impl Fn(Option<&SessionId>) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(open))
    }
}

impl std::fmt::Debug for Reopen {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Reopen")
    }
}

/// A connection to the daemon, with what it knew when the connection was
/// made and what it reports since.
pub(crate) struct Connection {
    client: Client,
    events: async_channel::Receiver<ClientEvent>,
    sessions: Vec<SessionInfo>,
    worktrees: Vec<WorktreeInfo>,
    repositories: Vec<RepositoryInfo>,
    daemon: DaemonBuild,
}

/// How the daemon compares with the `gypaete` program that goes with this
/// window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DaemonBuild {
    /// It is the build of that program, or there is nothing to compare it
    /// with.
    #[default]
    Same,
    /// It is another build: it can be older, and not know what the window
    /// asks. Said where the buttons are, with the way to replace it.
    Other,
    /// It is another build, which took the place of the one of this
    /// window: the window is the one that is out of date. It opens again
    /// as the build that is where it was started from, if there is another
    /// one there. Otherwise it is said where the buttons are, without the
    /// way to replace the daemon, which would bring back what was
    /// replaced.
    Successor,
}

impl Connector {
    /// Connects to the daemon and asks for its sessions. This waits for the
    /// daemon: not to be called on the UI thread once the window is open.
    pub(crate) fn connect(&self) -> Result<Connection, ClientError> {
        // The daemon reports on a thread of the client library; the window
        // listens on the UI thread.
        let (sender, events) = async_channel::unbounded();
        let on_event = move |event| {
            // Fails only when the window is gone.
            let _ = sender.try_send(event);
        };
        let client = match &self.daemon_program {
            Some(program) if self.starts_daemon => {
                Client::connect_or_start(&self.runtime_dir, program, &SOFTWARE, on_event)
            }
            _ => Client::connect(&self.runtime_dir.daemon_socket(), &SOFTWARE, on_event),
        }?;
        let told = |told: fn(&Client, &Path) -> Option<bool>| {
            self.daemon_program
                .as_deref()
                .and_then(|program| told(&client, program))
        };
        let daemon = if told(Client::daemon_replaced_build_of) == Some(true) {
            DaemonBuild::Successor
        } else if told(Client::daemon_is_build_of) == Some(false) {
            DaemonBuild::Other
        } else {
            DaemonBuild::Same
        };
        // In this order: a session that appears in between is in both the
        // list and the events, which is harmless; the other way round it
        // would be in neither.
        client.subscribe()?;
        let sessions = client.list_sessions()?;
        // A daemon older than this window does not know the question: the
        // places of the list are then those of the sessions alone.
        let worktrees = client.list_worktrees("").unwrap_or_default();
        let repositories = client.list_repositories().unwrap_or_default();
        Ok(Connection {
            client,
            events,
            sessions,
            worktrees,
            repositories,
            daemon,
        })
    }
}

/// Why a daemon that does not know how to stop was not restarted, and what
/// is left to do, for a [`Said::Refusal`].
fn too_old_to_stop(process: Option<u32>) -> String {
    let how = match process {
        Some(process) => format!("`kill {process}` in a terminal ends it"),
        None => "ending its process stops it".to_owned(),
    };
    format!(
        "it is too old to be asked: {how}, its sessions keep running, and this window then \
         starts the next daemon"
    )
}

impl Workspace {
    /// Why there is no connection to the daemon, if one could not be made.
    #[cfg(test)]
    pub(crate) fn disconnected(&self) -> Option<&str> {
        self.disconnected.as_deref()
    }

    /// Whether there is a connection to the daemon.
    #[cfg(test)]
    pub(crate) fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    /// Whether a connection to the daemon is being made again.
    #[cfg(test)]
    pub(crate) fn is_reconnecting(&self) -> bool {
        self.reconnecting
    }

    /// Takes a new connection as the one to work with, and brings what is
    /// shown in line with what its daemon knows.
    pub(super) fn adopt(
        &mut self,
        connection: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Connection {
            client,
            events,
            sessions,
            worktrees,
            repositories,
            daemon,
        } = connection;
        // Those of other computers did not go with this daemon.
        self.sessions
            .retain(|known| computer_of(known.id.as_str()).is_some());
        self.sessions.extend(sessions);
        let here = Computer::here();
        self.set_worktrees(&here, worktrees);
        self.set_repositories(&here, repositories);
        // This daemon is still to be asked.
        self.groups = Groups::default();
        self.daemon = daemon;
        places::arrange(&mut self.sessions, &self.worktrees);
        self.note_what_was_removed();
        self.disconnected = None;
        // Before any terminal is asked for: the first screen of each has the
        // colors of the window.
        client.set_palette(theme::current(cx).palette());

        // Sessions that ended while we were away are gone; the others are
        // followed through the new connection.
        let known = |session: &SessionId| self.sessions.iter().any(|known| known.id == *session);
        let gone: Vec<SessionId> = self.views.keys().filter(|id| !known(id)).cloned().collect();
        for session in gone {
            self.forget(&session);
        }
        self.tidy_pages();
        // Those that were stopped meanwhile have no terminal to follow.
        let sessions = &self.sessions;
        self.views.retain(|session, _| {
            !sessions
                .iter()
                .any(|known| known.id == *session && known.stopped)
        });
        if let Some(selected) = self.selected()
            && !self.sessions.iter().any(|known| known.id == *selected)
        {
            self.selection = self.latest();
        }
        self.leave_what_is_gone();
        self.client = Some(client);
        self.reconnect_views(&here, window, cx);
        self.reconnect_review(cx);
        self.list_questions(window, cx);
        self.refresh_project(window, cx);
        // Those of the other computers are asked for as they answer.
        self.read_decisions_on(None, window, cx);
        self.show_selection(window, cx);
        self.list_agents(window, cx);
        self.list_usage(window, cx);
        self.keep_fetching(cx);

        // A daemon of another build took the place of the build of this
        // window. When that build, or a later one, is also where the window
        // was started from, the window opens again as it, on the session it
        // shows: whoever replaced the daemon asked for the new build.
        if self.daemon == DaemonBuild::Successor
            && let Some(reopen) = &self.connector.reopen
            && (reopen.0)(self.selected())
        {
            self.reopened = true;
            cx.quit();
        }

        self.events_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.handle_event(&Computer::here(), event, window, cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Connects again, away from the UI thread. The sessions did not wait
    /// for us: a daemon that is running, or the one this starts, has them.
    pub(super) fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reconnecting {
            return;
        }
        self.reconnecting = true;
        let connector = self.connector.clone();
        let connecting = cx.background_spawn(async move { connector.connect() });
        cx.spawn_in(window, async move |this, cx| {
            let connected = connecting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reconnecting = false;
                match connected {
                    Ok(connection) => this.adopt(connection, window, cx),
                    // Not tried again until the user asks: nothing here runs
                    // on a timer.
                    Err(error) => this.disconnected = Some(describe(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Has the daemon of this window take the place of the one that runs.
    /// The sessions keep running.
    ///
    /// It is the next daemon that asks the other one to stop, and it holds
    /// the lock on starting meanwhile. The daemon that stops hangs up, and
    /// the window connects again as after any loss of the connection; so do
    /// the other clients, which would each start the daemon of their own
    /// program if they found none: they all wait for the next daemon, and
    /// find the sessions there.
    ///
    /// A window that starts no daemon only asks the one that runs to stop.
    pub(crate) fn restart_daemon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let process = self.connector.runtime_dir.daemon_pid();
        let connector = self.connector.clone();
        let stopping = cx.background_spawn(async move {
            match &connector.daemon_program {
                Some(program) if connector.starts_daemon => {
                    replace_daemon(program, &connector.runtime_dir)
                }
                _ => client.stop_daemon(),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = stopping.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let why = if error.is_unsupported() {
                        too_old_to_stop(process)
                    } else {
                        describe(&error)
                    };
                    let refusal = Said::Refusal {
                        what: "The daemon was not restarted".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }
}
