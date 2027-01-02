//! How the daemon reaches the paired computers, whose main branches it
//! follows (ADR 0053): as any client of this computer does, through the
//! link. It starts nothing, neither a link here nor a daemon there: it
//! follows them while both run.

use std::path::PathBuf;
use std::sync::Arc;

use gypaete_client::{
    Client, ClientEvent, LinkStatus, MainBranch, SessionInfo, Waiting, WorktreeInfo, watch_link,
};
use gypaete_daemon::{Following, FromComputer, OtherComputers, PairedComputer, Reaching, Source};
use gypaete_proto::local::RuntimeDir;

use crate::{SOFTWARE, explain, git_remote};

pub(crate) struct ThroughTheLink {
    pub(crate) directory: RuntimeDir,
    /// This program, which git runs under another name.
    pub(crate) program: PathBuf,
}

struct Connected(Client);

impl Following for Connected {
    fn mains(&self) -> Result<Vec<MainBranch>, String> {
        self.0.list_mains(true).map_err(|error| {
            if error.is_unsupported() {
                "its daemon is too old to tell them".to_owned()
            } else {
                explain(error)
            }
        })
    }

    fn place(&self, repository: &str) -> Result<(Vec<SessionInfo>, Vec<WorktreeInfo>), String> {
        let sessions = self.0.list_sessions().map_err(explain)?;
        Ok((
            sessions,
            self.0.list_worktrees(repository).map_err(explain)?,
        ))
    }

    fn watch(&self) -> Result<(), String> {
        self.0.subscribe().map_err(explain)
    }
}

struct Reached(Waiting);

impl Reaching for Reached {
    fn wait(
        &self,
        told: Box<dyn Fn(FromComputer) + Send + Sync>,
    ) -> Result<Box<dyn Following>, String> {
        let on_event = move |event| {
            if let Some(what) = worth_telling(event) {
                told(what);
            }
        };
        let client = self.0.wait(&SOFTWARE, on_event).map_err(explain)?;
        Ok(Box::new(Connected(client)))
    }

    fn give_up(&self) {
        self.0.give_up();
    }
}

/// What the daemon here is told of what happens on another computer.
fn worth_telling(event: ClientEvent) -> Option<FromComputer> {
    match event {
        ClientEvent::MainsChanged(mains) => Some(FromComputer::Mains(mains)),
        ClientEvent::SessionAdded(session) => {
            (!session.agent.is_empty()).then_some(FromComputer::Agents)
        }
        // Whether it had an agent is not said of one that is gone.
        ClientEvent::SessionRemoved(_) => Some(FromComputer::Agents),
        ClientEvent::Disconnected => Some(FromComputer::Gone),
        _ => None,
    }
}

fn paired(status: LinkStatus) -> Vec<PairedComputer> {
    let offline = status.offline;
    status
        .computers
        .into_iter()
        .map(|computer| PairedComputer {
            closed: offline || computer.disconnected,
            heard: computer.nearby,
            connections_in: computer.connections_in,
            name: computer.name,
        })
        .collect()
}

impl OtherComputers for ThroughTheLink {
    fn watch(&self, told: Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>) {
        let watching = watch_link(&self.directory, move |status| told(status.map(paired)));
        if let Err(error) = watching {
            log::warn!("the paired computers are not followed: {error}");
        }
    }

    fn reach(&self, computer: &str) -> Result<Arc<dyn Reaching>, String> {
        let socket = self
            .directory
            .computer_socket(computer)
            .ok_or_else(|| format!("{computer:?} cannot name a computer"))?;
        let waiting = Waiting::on(&socket, computer).map_err(explain)?;
        Ok(Arc::new(Reached(waiting)))
    }

    fn source(&self, computer: &str, repository: &str) -> Result<Source, String> {
        let place = git_remote::install(&self.directory, &self.program)
            .map_err(|error| format!("git cannot be told how to reach it: {error}"))?;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let places = std::iter::once(place).chain(std::env::split_paths(&path));
        let path = std::env::join_paths(places).map_err(|error| error.to_string())?;
        let directory = self.directory.path().as_os_str().to_owned();
        Ok(Source {
            url: git_remote::address(computer, repository),
            env: vec![
                ("PATH".into(), path),
                ("GYPAETE_RUNTIME_DIR".into(), directory),
                // Whatever the user allows git elsewhere, and nothing else.
                ("GIT_ALLOW_PROTOCOL".into(), "gypaete".into()),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::ComputerStatus;

    use super::*;

    #[test]
    fn an_agent_that_comes_or_goes_there_is_told() {
        let gone = ClientEvent::SessionRemoved(gypaete_client::SessionId::new("3"));
        assert_eq!(worth_telling(gone), Some(FromComputer::Agents));
        let lost = ClientEvent::Disconnected;
        assert_eq!(worth_telling(lost), Some(FromComputer::Gone));
        assert_eq!(worth_telling(ClientEvent::WorktreesChanged), None);
    }

    #[test]
    fn a_computer_the_user_wants_no_connection_with_is_closed() {
        let status = |offline, disconnected| LinkStatus {
            offline,
            computers: vec![ComputerStatus {
                name: "desk".to_owned(),
                connections_in: 2,
                nearby: true,
                disconnected,
                ..ComputerStatus::default()
            }],
            ..LinkStatus::default()
        };
        let told = paired(status(false, false));
        assert_eq!(
            told,
            [PairedComputer {
                name: "desk".to_owned(),
                closed: false,
                heard: true,
                connections_in: 2,
            }]
        );
        assert!(paired(status(true, false))[0].closed);
        assert!(paired(status(false, true))[0].closed);
    }
}
