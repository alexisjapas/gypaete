//! Where the sessions are: the list of the window, arranged by worktree.
//!
//! A task is a worktree, and its sessions are its agent and the terminals
//! opened beside it: they are listed together, under the name of their
//! worktree. Nothing changes for whoever told the daemon of no repository.

use std::collections::HashMap;

use gypaete_client::SessionInfo;

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// What the sessions below it have in common: where they are.
    Heading(String),
    /// The session at this index.
    Session(usize),
}

/// Where a session is, for sessions to be told together or apart.
fn place(session: &SessionInfo) -> (&str, &str) {
    (&session.repository, &session.worktree)
}

/// Puts the sessions in the order the list shows them: those of one
/// worktree together and oldest first, the worktrees in the order of their
/// oldest session. A worktree does not move when a session is added to it.
pub(crate) fn arrange(sessions: &mut [SessionInfo]) {
    let mut oldest: HashMap<(String, String), u64> = HashMap::new();
    for session in sessions.iter() {
        let (repository, worktree) = place(session);
        oldest
            .entry((repository.to_owned(), worktree.to_owned()))
            .and_modify(|oldest| *oldest = (*oldest).min(session.created_unix_ms))
            .or_insert(session.created_unix_ms);
    }
    sessions.sort_by_cached_key(|session| {
        let (repository, worktree) = place(session);
        let key = (repository.to_owned(), worktree.to_owned());
        let first = oldest.get(&key).copied().unwrap_or_default();
        (first, key, session.created_unix_ms)
    });
}

/// The session that was started last, wherever the list shows it.
pub(crate) fn latest(sessions: &[SessionInfo]) -> Option<&SessionInfo> {
    sessions
        .iter()
        .max_by_key(|session| session.created_unix_ms)
}

/// The lines of the list, for sessions in the order [`arrange`] gave them.
/// There are headings only when a session is in a repository the daemon
/// knows.
pub(crate) fn rows(sessions: &[SessionInfo]) -> Vec<Row> {
    let placed = sessions
        .iter()
        .any(|session| !session.repository.is_empty());
    let mut rows = Vec::with_capacity(sessions.len());
    let mut previous = None;
    for (index, session) in sessions.iter().enumerate() {
        if placed && previous != Some(place(session)) {
            rows.push(Row::Heading(heading(session)));
        }
        previous = Some(place(session));
        rows.push(Row::Session(index));
    }
    rows
}

/// What is written above the sessions of one place.
fn heading(session: &SessionInfo) -> String {
    match place(session) {
        ("", _) => "No repository".to_owned(),
        (repository, "") => repository.to_owned(),
        (repository, worktree) => format!("{repository} / {worktree}"),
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
        }
    }

    fn ids(sessions: &[SessionInfo]) -> Vec<&str> {
        sessions.iter().map(|session| session.id.as_str()).collect()
    }

    #[test]
    fn without_a_repository_the_list_is_the_sessions_oldest_first() {
        let mut sessions = vec![
            session("3", 30, "", ""),
            session("1", 10, "", ""),
            session("2", 20, "", ""),
        ];
        arrange(&mut sessions);
        assert_eq!(ids(&sessions), ["1", "2", "3"]);
        assert_eq!(
            rows(&sessions),
            [Row::Session(0), Row::Session(1), Row::Session(2)]
        );
        assert_eq!(rows(&[]), []);
    }

    #[test]
    fn the_latest_session_is_the_one_started_last_wherever_it_is_listed() {
        let mut sessions = vec![
            session("1", 10, "app", "fix"),
            session("2", 20, "", ""),
            session("3", 30, "app", "fix"),
        ];
        arrange(&mut sessions);
        assert_eq!(ids(&sessions), ["1", "3", "2"]);
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("3")
        );
        assert!(latest(&[]).is_none());
    }

    #[test]
    fn the_sessions_of_a_worktree_are_listed_together_under_its_name() {
        let mut sessions = vec![
            session("1", 10, "app", "fix"),
            session("2", 20, "", ""),
            session("3", 30, "app", ""),
            session("4", 40, "app", "fix"),
            session("5", 50, "site", "fix"),
            session("6", 60, "", ""),
        ];
        arrange(&mut sessions);
        // A terminal opened later in a worktree goes with it, and does not
        // move it.
        assert_eq!(ids(&sessions), ["1", "4", "2", "6", "3", "5"]);
        assert_eq!(
            rows(&sessions),
            [
                Row::Heading("app / fix".to_owned()),
                Row::Session(0),
                Row::Session(1),
                Row::Heading("No repository".to_owned()),
                Row::Session(2),
                Row::Session(3),
                Row::Heading("app".to_owned()),
                Row::Session(4),
                Row::Heading("site / fix".to_owned()),
                Row::Session(5),
            ]
        );
    }
}
