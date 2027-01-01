//! What each agent is doing, in the few words it told (ADR 0067), while a
//! page that shows it is looked at.
//!
//! Each daemon is asked for what is new once what it told last was drawn, as
//! for the frames of a terminal: a window that is not drawn asks for nothing,
//! and however fast an agent goes, no more is told than is seen.

use std::collections::HashMap;

use gypaete_client::{Activity, SessionId, SessionInfo, Status};

use super::Workspace;
use crate::computers::Computer;

/// What the daemon of one computer told.
#[derive(Default)]
struct Told {
    /// The number of its last answer.
    seen: u64,
    /// It was asked, and has not answered yet: it does once there is
    /// something else to tell, or never when it is too old to.
    asked: bool,
    doing: HashMap<SessionId, String>,
}

/// By the name of the computer: none for this one.
#[derive(Default)]
pub(super) struct Doing(HashMap<Option<String>, Told>);

impl Doing {
    fn take(&mut self, computer: &Computer, activity: Activity) {
        let told = self.0.entry(computer.name().map(str::to_owned));
        let told = told.or_default();
        told.asked = false;
        told.seen = activity.number;
        let doing = activity.doing.into_iter();
        told.doing = doing
            .map(|(session, doing)| (computer.session(&session), doing))
            .collect();
    }

    /// Forgets what a computer told: the connection to it is another one, or
    /// is lost.
    pub(super) fn forget(&mut self, computer: &Computer) {
        self.0.remove(&computer.name().map(str::to_owned));
    }
}

impl Workspace {
    pub(super) fn were_told_what_is_done(&mut self, computer: &Computer, activity: Activity) {
        self.doing.take(computer, activity);
    }

    /// Asks for what is new, of the computers where one of these sessions is
    /// at work.
    pub(super) fn ask_what_is_done(&mut self, project: &str) {
        let shown = self.others.shown_as(project);
        let mut computers: Vec<Computer> = Vec::new();
        for tab in &self.sessions {
            let is_there = self.others.shown_as(&tab.repository) == shown;
            if tab.status == Status::Working && is_there {
                let computer = self.computer_of(tab.id.as_str());
                if !computers.contains(&computer) {
                    computers.push(computer);
                }
            }
        }
        let daemons = self.daemons();
        for computer in computers {
            let told = self.doing.0.entry(computer.name().map(str::to_owned));
            let told = told.or_default();
            if !told.asked
                && let Ok(client) = daemons.client(&computer)
            {
                told.asked = client.next_activity(told.seen).is_ok();
            }
        }
    }

    /// Whether a daemon was asked for what is new, and has not answered.
    #[cfg(test)]
    pub(crate) fn waits_for_what_is_done(&self) -> bool {
        self.doing.0.values().any(|told| told.asked)
    }

    /// What the agent of a session is doing. `None` when it does not tell, and
    /// when it is not at work.
    pub(super) fn doing(&self, tab: &SessionInfo) -> Option<&str> {
        if tab.status != Status::Working {
            return None;
        }
        let computer = self.computer_of(tab.id.as_str());
        let told = self.doing.0.get(&computer.name().map(str::to_owned))?;
        told.doing.get(&tab.id).map(String::as_str)
    }
}
