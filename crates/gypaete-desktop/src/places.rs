//! Where the sessions are: the list of the window, arranged by worktree.
//!
//! A task is a worktree, and its sessions are its agent and the terminals
//! opened beside it: they are listed together, under the name of their
//! worktree. A worktree the daemon knows is listed even when it has no
//! session, so that it can be returned to or removed. The sessions of no
//! repository have a line of their own, which is always there: it is where
//! one is started.

use gypaete_client::{SessionInfo, WorktreeInfo};

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// What is above the sessions of no repository. Always the first line.
    Terminals,
    /// What the sessions below it have in common: where they are.
    Heading(Heading),
    /// The session at this index.
    Session(usize),
    /// What parts the sessions of no repository from the repositories.
    Separator,
}

/// The line of one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    pub(crate) text: String,
    /// The index of the worktree this is, among those the daemon listed:
    /// what a session can be started in, and what can be removed. `None`
    /// for a place the daemon did not list.
    pub(crate) worktree: Option<usize>,
}

/// Where a session is, for sessions to be told together or apart.
fn place(session: &SessionInfo) -> (&str, &str) {
    (&session.repository, &session.worktree)
}

/// Whether a session is in a worktree.
fn is_in(session: &SessionInfo, worktree: &WorktreeInfo) -> bool {
    place(session) == (worktree.repository.as_str(), worktree.name.as_str())
}

/// Puts the sessions in the order the list shows them: those of no
/// repository, then those of each worktree in the order the daemon lists the
/// worktrees, then those of places it did not list. The sessions of one
/// place are oldest first. A place does not move when a session is added to
/// it or leaves it.
pub(crate) fn arrange(sessions: &mut [SessionInfo], worktrees: &[WorktreeInfo]) {
    sessions.sort_by_cached_key(|session| {
        let listed = worktrees
            .iter()
            .position(|worktree| is_in(session, worktree));
        let where_it_is = match listed {
            _ if session.repository.is_empty() => (0, 0, String::new(), String::new()),
            Some(index) => (1, index, String::new(), String::new()),
            None => (2, 0, session.repository.clone(), session.worktree.clone()),
        };
        (where_it_is, session.created_unix_ms)
    });
}

/// The session to show when none was asked for: the one that was started
/// last, wherever the list shows it, among those that run if any does. A
/// stopped session shows nothing until it is started again.
pub(crate) fn latest(sessions: &[SessionInfo]) -> Option<&SessionInfo> {
    sessions
        .iter()
        .max_by_key(|session| (!session.stopped, session.created_unix_ms))
}

/// The lines of the list, for sessions in the order [`arrange`] gave them
/// with the same worktrees. The sessions of no repository are set apart from
/// the repositories, when there are any.
pub(crate) fn rows(sessions: &[SessionInfo], worktrees: &[WorktreeInfo]) -> Vec<Row> {
    let mut rows = Vec::with_capacity(sessions.len() + worktrees.len() + 2);
    let unplaced = sessions
        .iter()
        .take_while(|session| session.repository.is_empty())
        .count();
    rows.push(Row::Terminals);
    rows.extend((0..unplaced).map(Row::Session));
    if !worktrees.is_empty() || unplaced < sessions.len() {
        rows.push(Row::Separator);
    }

    let mut next = unplaced;
    for (index, worktree) in worktrees.iter().enumerate() {
        rows.push(Row::Heading(Heading {
            text: heading(&worktree.repository, &worktree.name),
            worktree: Some(index),
        }));
        while sessions
            .get(next)
            .is_some_and(|session| is_in(session, worktree))
        {
            rows.push(Row::Session(next));
            next += 1;
        }
    }

    // What the daemon did not list: a worktree it has not told of yet, or
    // the places of a daemon that lists none.
    let mut previous = None;
    for (index, session) in sessions.iter().enumerate().skip(next) {
        if previous != Some(place(session)) {
            rows.push(Row::Heading(Heading {
                text: heading(&session.repository, &session.worktree),
                worktree: None,
            }));
        }
        previous = Some(place(session));
        rows.push(Row::Session(index));
    }
    rows
}

/// Whether the daemon listed the place of a session, or the session is in
/// no repository at all.
pub(crate) fn is_listed(session: &SessionInfo, worktrees: &[WorktreeInfo]) -> bool {
    session.repository.is_empty() || worktrees.iter().any(|worktree| is_in(session, worktree))
}

/// What is written above the sessions of one place of a repository.
pub(crate) fn heading(repository: &str, worktree: &str) -> String {
    if worktree.is_empty() {
        repository.to_owned()
    } else {
        format!("{repository} / {worktree}")
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{SessionId, Status};
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, created: u64, repository: &str, worktree: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "sh".to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: created,
            size: GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
            agent: String::new(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
            host_is_another_build: false,
            stopped: false,
        }
    }

    fn worktree(repository: &str, name: &str) -> WorktreeInfo {
        WorktreeInfo {
            repository: repository.to_owned(),
            name: name.to_owned(),
            ..WorktreeInfo::default()
        }
    }

    fn ids(sessions: &[SessionInfo]) -> Vec<&str> {
        sessions.iter().map(|session| session.id.as_str()).collect()
    }

    fn place_of(text: &str, worktree: Option<usize>) -> Row {
        Row::Heading(Heading {
            text: text.to_owned(),
            worktree,
        })
    }

    #[test]
    fn without_a_repository_the_list_is_the_sessions_oldest_first() {
        let mut sessions = vec![
            session("3", 30, "", ""),
            session("1", 10, "", ""),
            session("2", 20, "", ""),
        ];
        arrange(&mut sessions, &[]);
        assert_eq!(ids(&sessions), ["1", "2", "3"]);
        assert_eq!(
            rows(&sessions, &[]),
            [
                Row::Terminals,
                Row::Session(0),
                Row::Session(1),
                Row::Session(2)
            ]
        );
        // The line stays without a session: one is started from it.
        assert_eq!(rows(&[], &[]), [Row::Terminals]);
    }

    #[test]
    fn the_latest_session_is_the_one_started_last_wherever_it_is_listed() {
        let mut sessions = vec![
            session("1", 10, "app", "fix"),
            session("2", 20, "", ""),
            session("3", 30, "app", "fix"),
        ];
        arrange(&mut sessions, &[worktree("app", "fix")]);
        assert_eq!(ids(&sessions), ["2", "1", "3"]);
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("3")
        );
        sessions.push(session("4", 25, "", ""));
        arrange(&mut sessions, &[worktree("app", "fix")]);
        assert_eq!(ids(&sessions), ["2", "4", "1", "3"]);
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("3")
        );
        assert!(latest(&[]).is_none());

        // A session that runs is shown rather than one that is stopped,
        // whichever was started last: a stopped one shows no terminal.
        sessions[3].stopped = true;
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("4")
        );
        for session in &mut sessions {
            session.stopped = true;
        }
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("3")
        );
    }

    #[test]
    fn every_worktree_the_daemon_lists_has_its_line_and_its_sessions() {
        let worktrees = [
            worktree("app", ""),
            worktree("app", "fix"),
            worktree("app", "idle"),
            worktree("site", ""),
        ];
        let mut sessions = vec![
            session("1", 10, "app", "fix"),
            session("2", 20, "", ""),
            session("3", 30, "app", ""),
            session("4", 40, "app", "fix"),
            session("5", 50, "", ""),
        ];
        arrange(&mut sessions, &worktrees);
        // A terminal opened later in a worktree goes with it.
        assert_eq!(ids(&sessions), ["2", "5", "3", "1", "4"]);
        assert_eq!(
            rows(&sessions, &worktrees),
            [
                Row::Terminals,
                Row::Session(0),
                Row::Session(1),
                Row::Separator,
                place_of("app", Some(0)),
                Row::Session(2),
                place_of("app / fix", Some(1)),
                Row::Session(3),
                Row::Session(4),
                // No session: it is there to be returned to, or removed.
                place_of("app / idle", Some(2)),
                place_of("site", Some(3)),
            ]
        );
        assert!(
            sessions
                .iter()
                .all(|session| is_listed(session, &worktrees))
        );

        assert_eq!(
            rows(&[], &worktrees[..1]),
            [Row::Terminals, Row::Separator, place_of("app", Some(0))]
        );
    }

    #[test]
    fn a_place_the_daemon_did_not_list_comes_last_under_its_name() {
        let worktrees = [worktree("app", "")];
        let mut sessions = vec![
            session("1", 10, "site", "fix"),
            session("2", 20, "app", ""),
            session("3", 30, "app", "new"),
            session("4", 40, "site", "fix"),
            session("5", 50, "", ""),
        ];
        arrange(&mut sessions, &worktrees);
        assert_eq!(ids(&sessions), ["5", "2", "3", "1", "4"]);
        assert_eq!(
            rows(&sessions, &worktrees),
            [
                Row::Terminals,
                Row::Session(0),
                Row::Separator,
                place_of("app", Some(0)),
                Row::Session(1),
                place_of("app / new", None),
                Row::Session(2),
                place_of("site / fix", None),
                Row::Session(3),
                Row::Session(4),
            ]
        );
        assert!(!is_listed(&sessions[2], &worktrees));
        assert!(is_listed(&sessions[1], &worktrees));
        assert!(is_listed(&sessions[0], &worktrees));

        // A daemon that lists nothing: the places are those of the sessions.
        arrange(&mut sessions, &[]);
        assert_eq!(
            rows(&sessions, &[]),
            [
                Row::Terminals,
                Row::Session(0),
                Row::Separator,
                place_of("app", None),
                Row::Session(1),
                place_of("app / new", None),
                Row::Session(2),
                place_of("site / fix", None),
                Row::Session(3),
                Row::Session(4),
            ]
        );
    }
}
