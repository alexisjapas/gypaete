//! Two agents in one folder: each can overwrite what the other does. It is
//! said between the tabs and the terminal, where it covers nothing and takes
//! no key. Nothing is prevented, and nothing has to be answered.

use gpui::{AnyElement, ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*};
use gypaete_client::{AgentInfo, SessionId, SessionInfo};

use super::Workspace;
use super::look::{Look, button, small};
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status;
use crate::zoom::px;

/// Whether an agent that can write runs in a session: a reviewer cannot, its
/// tools that write are denied. One that was typed in a terminal is not
/// known: the program of the session is a shell.
fn runs_an_agent(session: &SessionInfo, agents: &[AgentInfo]) -> bool {
    let name = status::agent(session);
    let is_one = !session.agent.is_empty() || agents.iter().any(|agent| agent.name == name);
    is_one && !session.is_reviewer() && !session.stopped && session.exit.is_none()
}

/// The agents that run in the same folder as that of `session`: in the same
/// working tree, wherever they were started in it, and outside of every
/// repository in the same directory. None when `session` runs no agent.
fn company<'a>(
    session: &SessionInfo,
    sessions: &'a [SessionInfo],
    agents: &[AgentInfo],
) -> Vec<&'a SessionInfo> {
    if !runs_an_agent(session, agents) {
        return Vec::new();
    }
    let place = Place::of(session);
    sessions
        .iter()
        .filter(|other| other.id != session.id && runs_an_agent(other, agents))
        .filter(|other| place.holds(other) && (!place.is_loose() || other.cwd == session.cwd))
        .collect()
}

/// Who is there too, in words.
fn in_words(company: &[&SessionInfo]) -> Option<String> {
    match company {
        [] => None,
        [one] => Some(format!(
            "“{}” is open in this folder too",
            status::label_without_sign(one)
        )),
        [one, others @ ..] => {
            let one = status::label_without_sign(one);
            let others = match others.len() {
                1 => "1 other".to_owned(),
                count => format!("{count} others"),
            };
            Some(format!("“{one}” and {others} are open in this folder too"))
        }
    }
}

impl Workspace {
    /// Says that the agent that is shown is not the only one in its folder,
    /// until the user puts it away or is left with one. Nothing where the
    /// changes are in the place of the terminal: no agent is shown there.
    pub(super) fn company_shown(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.in_page() || !self.answers(&self.place.repository) || self.is_side_whole() {
            return None;
        }
        let selected = self.selected().and_then(|shown| self.session(shown));
        // Those that share the screen too: going from one to the other does
        // not move the terminals.
        let on_screen = selected.into_iter().chain(self.panes());
        let (shown, company) = on_screen
            .map(|shown| (shown, company(shown, &self.sessions, &self.agents)))
            .find(|(_, company)| !company.is_empty())?;
        let together: Vec<SessionId> = company
            .iter()
            .chain([&shown])
            .map(|one| one.id.clone())
            .collect();
        if together.iter().all(|one| self.company_seen.contains(one)) {
            return None;
        }
        let colors = look.colors;
        Some(
            div()
                .flex_shrink_0()
                .px(px(20.))
                .py(px(8.))
                .bg(colors.raised)
                .border_b_1()
                .border_color(colors.line)
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            small("Each can overwrite what the other writes")
                                .truncate()
                                .text_color(colors.dim),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(SharedString::from(in_words(&company)?)),
                        ),
                )
                .child(
                    button("dismiss-company", "Dismiss", false, look)
                        .named(&self.drawn, || "dismiss-company".to_owned())
                        .relative()
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _: &mut Window, cx| {
                                this.company_seen.extend(together.iter().cloned());
                                cx.notify();
                            }),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Exit, SessionReview, Status};
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, program: &str, worktree: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: program.to_owned(),
            args: Vec::new(),
            cwd: format!("/work/{worktree}"),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: format!("✳ Task {id}"),
            exit: None,
            pid: 0,
            agent: if program == "claude" { program } else { "" }.to_owned(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    /// What is said with the first of the sessions on the screen.
    fn said(sessions: &[SessionInfo]) -> Option<String> {
        let agents = [AgentInfo {
            name: "opencode".to_owned(),
            ..AgentInfo::default()
        }];
        in_words(&company(&sessions[0], sessions, &agents))
    }

    #[test]
    fn another_agent_of_the_same_working_tree_is_named() {
        let first = session("1", "claude", "");
        let second = session("2", "claude", "");
        let words = Some("“Task 2” is open in this folder too");
        assert_eq!(said(&[first.clone(), second.clone()]).as_deref(), words);

        // Wherever in the working tree it was started.
        let deeper = SessionInfo {
            cwd: "/work/docs".to_owned(),
            ..second.clone()
        };
        assert_eq!(said(&[first.clone(), deeper]).as_deref(), words);

        // One that Gypaete is told nothing of is an agent too.
        let silent = session("2", "/usr/bin/opencode", "");
        assert_eq!(said(&[first.clone(), silent]).as_deref(), words);

        let third = session("3", "claude", "");
        assert_eq!(
            said(&[first, second, third]).as_deref(),
            Some("“Task 2” and 1 other are open in this folder too")
        );
    }

    #[test]
    fn nothing_is_said_of_what_writes_nothing_there() {
        let first = session("1", "claude", "");
        let second = session("2", "claude", "");
        let stopped = SessionInfo {
            stopped: true,
            ..second.clone()
        };
        let ended = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..second.clone()
        };
        let mut reviewer = second.clone();
        reviewer.review = Some(SessionReview::Reviewer);
        assert_eq!(said(&[first.clone(), reviewer.clone()]), None);
        assert_eq!(said(&[reviewer, first.clone()]), None);

        let shell = session("2", "/bin/bash", "");
        let elsewhere = session("2", "claude", "fix");
        for other in [stopped, ended, shell.clone(), elsewhere] {
            assert_eq!(said(&[first.clone(), other]), None);
        }
        // A terminal beside an agent has no company either.
        assert_eq!(said(&[shell, first]), None);
    }

    #[test]
    fn outside_of_every_repository_the_directory_counts() {
        let loose = |id: &str, cwd: &str| SessionInfo {
            repository: String::new(),
            cwd: cwd.to_owned(),
            ..session(id, "claude", "")
        };
        assert!(said(&[loose("1", "/a"), loose("2", "/a")]).is_some());
        assert_eq!(said(&[loose("1", "/a"), loose("2", "/b")]), None);
    }
}
