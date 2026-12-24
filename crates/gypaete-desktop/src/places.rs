//! Where the sessions are: the list of the window, and the tabs of a place
//! (ADR 0024).
//!
//! The list shows places, not sessions: what is in no repository first,
//! then every repository with its working trees, the main one first and
//! those attached to it under it. The sessions of a place are its tabs: its
//! agents and its terminals. A worktree the daemon knows is listed even
//! when it has no session, so that it can be returned to or removed, and
//! the place of what is in no repository is always there: it is where a
//! terminal is started.

use std::path::Path;

use gypaete_client::{SessionId, SessionInfo, WorktreeInfo};

/// Where sessions are: one working tree of a repository, or outside of
/// every repository.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    /// The name of the repository; empty outside of every repository.
    pub(crate) repository: String,
    /// The name of the worktree; empty for the main working tree.
    pub(crate) worktree: String,
}

impl Place {
    pub(crate) fn new(repository: &str, worktree: &str) -> Self {
        Self {
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
        }
    }

    /// Where a session is.
    pub(crate) fn of(session: &SessionInfo) -> Self {
        Self::new(&session.repository, &session.worktree)
    }

    pub(crate) fn of_worktree(worktree: &WorktreeInfo) -> Self {
        Self::new(&worktree.repository, &worktree.name)
    }

    /// Outside of every repository.
    pub(crate) fn is_loose(&self) -> bool {
        self.repository.is_empty()
    }

    /// A worktree attached to a repository, rather than its main working
    /// tree.
    pub(crate) fn is_attached(&self) -> bool {
        !self.worktree.is_empty()
    }

    pub(crate) fn holds(&self, session: &SessionInfo) -> bool {
        self.repository == session.repository && self.worktree == session.worktree
    }
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// The place of what is in no repository. Always the first line.
    Terminals,
    /// What parts it from the repositories.
    Separator,
    /// The name of a repository, above its working trees.
    Repository {
        name: String,
        /// The daemon listed it: a worktree can be made of it, and it can
        /// be forgotten. Not so for one only a session told of.
        listed: bool,
    },
    /// One working tree of the repository above: the main one first, then
    /// those attached to it.
    Worktree(Line),
}

/// The line of one working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) place: Place,
    /// The index of the worktree among those the daemon listed: what can
    /// be removed, and whose branch is known. `None` for a place only a
    /// session told of.
    pub(crate) listed: Option<usize>,
    /// No other working tree of the repository follows: where what ties
    /// the attached worktrees to the main one ends.
    pub(crate) last: bool,
}

/// Whether a session is in a worktree.
fn is_in(session: &SessionInfo, worktree: &WorktreeInfo) -> bool {
    Place::of_worktree(worktree).holds(session)
}

/// Puts the sessions in the order their tabs are shown: those of no
/// repository, then those of each worktree in the order the daemon lists the
/// worktrees, then those of places it did not list. The sessions of one
/// place are oldest first: a tab does not move when another is added or
/// leaves.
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

/// The tabs of a place: its sessions, in the order [`arrange`] gave them.
pub(crate) fn tabs<'a>(
    sessions: &'a [SessionInfo],
    place: &'a Place,
) -> impl Iterator<Item = &'a SessionInfo> {
    sessions.iter().filter(move |session| place.holds(session))
}

/// The sessions that go with a worktree when it is removed: its tabs, and
/// what was started inside its directory from elsewhere, as before the
/// repository was known.
pub(crate) fn inside<'a>(
    sessions: &'a [SessionInfo],
    place: &'a Place,
    directory: Option<&'a str>,
) -> impl Iterator<Item = &'a SessionInfo> {
    sessions.iter().filter(move |session| {
        place.holds(session)
            || directory.is_some_and(|directory| Path::new(&session.cwd).starts_with(directory))
    })
}

/// The session to show when none was asked for: the one that was started
/// last, wherever it is, among those that run if any does. A stopped
/// session shows nothing until it is started again.
pub(crate) fn latest(sessions: &[SessionInfo]) -> Option<&SessionInfo> {
    sessions
        .iter()
        .max_by_key(|session| (!session.stopped, session.created_unix_ms))
}

/// The tab to show in a place when none was looked at there: as
/// [`latest`], among its own.
pub(crate) fn latest_in<'a>(sessions: &'a [SessionInfo], place: &Place) -> Option<&'a SessionInfo> {
    sessions
        .iter()
        .filter(|session| place.holds(session))
        .max_by_key(|session| (!session.stopped, session.created_unix_ms))
}

/// How many worktrees of a repository a folded list shows under its main
/// working tree, when it has more: the last one of them says how many
/// others there are.
const STACKED: usize = 4;

/// Which lines of a repository a folded list shows, in their order, given
/// how little each can be left out: the first line, all those of rank 0, and
/// then as many as there is room for, the lowest ranks first.
pub(crate) fn that_fit(ranks: &[u8]) -> Vec<usize> {
    if ranks.len() <= 1 + STACKED {
        return (0..ranks.len()).collect();
    }
    let mut attached: Vec<usize> = (1..ranks.len()).collect();
    attached.sort_by_key(|at| ranks[*at]);
    let needed = attached.iter().filter(|at| ranks[**at] == 0).count();
    attached.truncate(needed.max(STACKED - 1));
    attached.push(0);
    attached.sort_unstable();
    attached
}

/// The tab that shares the room with one that is dropped on a side of its
/// own terminal: among those that are not `shown` already, the one that was
/// looked at last. When none was, the one that is nearest among `tabs`, the
/// one after it first.
pub(crate) fn to_share_with(
    dragged: &SessionId,
    tabs: &[&SessionId],
    looked_at: &[SessionId],
    shown: impl Fn(&SessionId) -> bool,
) -> Option<SessionId> {
    let free = |tab: &SessionId| tab != dragged && tabs.contains(&tab) && !shown(tab);
    let last = looked_at.iter().rev().find(|tab| free(tab));
    let nearest = || {
        let at = tabs.iter().position(|tab| *tab == dragged)?;
        let (before, after) = (tabs[..at].iter().rev(), tabs[at + 1..].iter());
        after.chain(before).copied().find(|tab| free(tab))
    };
    last.or_else(nearest).cloned()
}

/// The lines of the list. A place the daemon did not list, which only a
/// session tells of, comes after the worktrees of its repository, and a
/// repository the daemon did not list after the others.
pub(crate) fn rows(sessions: &[SessionInfo], worktrees: &[WorktreeInfo]) -> Vec<Row> {
    /// A repository with its places, and where the daemon listed each.
    struct Repository<'a> {
        name: &'a str,
        listed: bool,
        places: Vec<(Place, Option<usize>)>,
    }

    // In the order they are shown.
    let mut repositories: Vec<Repository<'_>> = Vec::new();
    for (index, worktree) in worktrees.iter().enumerate() {
        let place = (Place::of_worktree(worktree), Some(index));
        match repositories
            .iter_mut()
            .find(|known| known.name == worktree.repository)
        {
            Some(known) => known.places.push(place),
            None => repositories.push(Repository {
                name: &worktree.repository,
                listed: true,
                places: vec![place],
            }),
        }
    }
    for session in sessions {
        if session.repository.is_empty() {
            continue;
        }
        let place = Place::of(session);
        let known = repositories
            .iter()
            .position(|known| known.name == session.repository);
        let index = known.unwrap_or_else(|| {
            repositories.push(Repository {
                name: &session.repository,
                listed: false,
                places: Vec::new(),
            });
            repositories.len() - 1
        });
        let places = &mut repositories[index].places;
        if !places.iter().any(|(known, _)| *known == place) {
            places.push((place, None));
        }
    }

    let mut rows = vec![Row::Terminals];
    if !repositories.is_empty() {
        rows.push(Row::Separator);
    }
    for Repository {
        name,
        listed,
        places,
    } in repositories
    {
        rows.push(Row::Repository {
            name: name.to_owned(),
            listed,
        });
        let count = places.len();
        rows.extend(
            places
                .into_iter()
                .enumerate()
                .map(|(index, (place, listed))| {
                    Row::Worktree(Line {
                        place,
                        listed,
                        last: index + 1 == count,
                    })
                }),
        );
    }
    rows
}

/// The places of the list, from its first line to its last.
pub(crate) fn places(rows: &[Row]) -> Vec<Place> {
    rows.iter()
        .filter_map(|row| match row {
            Row::Terminals => Some(Place::default()),
            Row::Worktree(line) => Some(line.place.clone()),
            Row::Separator | Row::Repository { .. } => None,
        })
        .collect()
}

/// Whether the daemon listed the place of a session, or the session is in
/// no repository at all.
pub(crate) fn is_listed(session: &SessionInfo, worktrees: &[WorktreeInfo]) -> bool {
    session.repository.is_empty() || worktrees.iter().any(|worktree| is_in(session, worktree))
}

/// What a working tree is called in the list: the branch it has checked
/// out, which is what tells it from the others of its repository. On no
/// branch, or when the daemon did not say, the name of the worktree.
pub(crate) fn name(place: &Place, worktree: Option<&WorktreeInfo>) -> String {
    match worktree {
        Some(worktree) if !worktree.branch.is_empty() => worktree.branch.clone(),
        // What it has checked out is not known.
        Some(worktree) if worktree.missing && !place.is_attached() => {
            "main working tree".to_owned()
        }
        Some(_) if !place.is_attached() => "(no branch)".to_owned(),
        None if !place.is_attached() => "main working tree".to_owned(),
        _ => place.worktree.clone(),
    }
}

/// The start of a name, for where there is no room for the rest.
pub(crate) fn initials(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric())
        .take(2)
        .collect()
}

/// What the stone of the page of a place is chosen by. It does not change when
/// the branch there does; what is said of the place has the branch.
pub(crate) fn heading(repository: &str, worktree: &str) -> String {
    if worktree.is_empty() {
        repository.to_owned()
    } else {
        format!("{repository} / {worktree}")
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::Status;
    use gypaete_term::GridSize;

    use super::*;

    #[test]
    fn a_folded_list_leaves_out_what_matters_least() {
        assert_eq!(that_fit(&[]), Vec::<usize>::new());
        assert_eq!(that_fit(&[5]), [0]);
        assert_eq!(that_fit(&[5, 5, 5, 5, 5]), [0, 1, 2, 3, 4]);
        // One more, and the last of the four says how many are left out.
        assert_eq!(that_fit(&[5, 5, 5, 5, 5, 5]), [0, 1, 2, 3]);
        assert_eq!(that_fit(&[5, 5, 2, 5, 1, 0]), [0, 2, 4, 5]);
        // What waits is never left out.
        assert_eq!(that_fit(&[5, 0, 0, 1, 0, 0, 5]), [0, 1, 2, 4, 5]);
    }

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
            proposals: Vec::new(),
            handovers: Vec::new(),
        }
    }

    fn worktree(repository: &str, name: &str) -> WorktreeInfo {
        WorktreeInfo {
            repository: repository.to_owned(),
            name: name.to_owned(),
            ..WorktreeInfo::default()
        }
    }

    #[test]
    fn the_last_tab_that_was_looked_at_shares_the_room_or_else_the_nearest() {
        let ids = ["a", "b", "c", "d"].map(SessionId::new);
        let tabs: Vec<&SessionId> = ids.iter().collect();
        let share = |dragged: &str, looked_at: &[&str], shown: &[&str]| {
            let looked_at: Vec<SessionId> =
                looked_at.iter().map(|tab| SessionId::new(*tab)).collect();
            to_share_with(&SessionId::new(dragged), &tabs, &looked_at, |tab| {
                shown.contains(&tab.as_str())
            })
            .map(|tab| tab.to_string())
        };
        // The one before it in time, wherever its tab is. One of another
        // place does not count.
        assert_eq!(share("b", &["c", "d", "x", "b"], &[]), Some("d".to_owned()));
        assert_eq!(share("b", &["d", "a", "b"], &["a"]), Some("d".to_owned()));
        // None was looked at: the one after it, or else before it.
        assert_eq!(share("b", &["b"], &[]), Some("c".to_owned()));
        assert_eq!(share("d", &[], &[]), Some("c".to_owned()));
        assert_eq!(share("d", &[], &["b", "c"]), Some("a".to_owned()));
        // Nothing is left to share with.
        assert_eq!(share("d", &["a"], &["a", "b", "c"]), None);
    }

    fn ids<'a>(sessions: impl IntoIterator<Item = &'a SessionInfo>) -> Vec<&'a str> {
        sessions
            .into_iter()
            .map(|session| session.id.as_str())
            .collect()
    }

    fn repository(name: &str, listed: bool) -> Row {
        Row::Repository {
            name: name.to_owned(),
            listed,
        }
    }

    fn line(repository: &str, worktree: &str, listed: Option<usize>, last: bool) -> Row {
        Row::Worktree(Line {
            place: Place::new(repository, worktree),
            listed,
            last,
        })
    }

    #[test]
    fn what_is_inside_a_worktree_goes_with_it() {
        let elsewhere = SessionInfo {
            cwd: "/trees/fixes".to_owned(),
            ..session("3", 30, "", "")
        };
        let unaware = SessionInfo {
            cwd: "/trees/fix/src".to_owned(),
            ..session("2", 20, "", "")
        };
        let sessions = [session("1", 10, "app", "fix"), unaware, elsewhere];
        let place = Place::new("app", "fix");
        let inside = |directory| ids(inside(&sessions, &place, directory));
        assert_eq!(inside(Some("/trees/fix")), ["1", "2"]);
        assert_eq!(inside(None), ["1"]);
    }

    #[test]
    fn a_name_is_cut_to_its_start() {
        assert_eq!(initials("gypaete"), "gy");
        assert_eq!(initials(".nixos-config"), "ni");
        assert_eq!(initials("é"), "é");
        assert_eq!(initials("(no branch)"), "no");
    }

    #[test]
    fn without_a_repository_the_list_is_one_place_and_its_tabs_are_oldest_first() {
        let mut sessions = vec![
            session("3", 30, "", ""),
            session("1", 10, "", ""),
            session("2", 20, "", ""),
        ];
        arrange(&mut sessions, &[]);
        assert_eq!(ids(&sessions), ["1", "2", "3"]);
        assert_eq!(rows(&sessions, &[]), [Row::Terminals]);
        assert_eq!(ids(tabs(&sessions, &Place::default())), ["1", "2", "3"]);
        // The line stays without a session: one is started from it.
        assert_eq!(rows(&[], &[]), [Row::Terminals]);
        assert_eq!(places(&rows(&[], &[])), [Place::default()]);
    }

    #[test]
    fn the_latest_session_is_the_one_started_last_wherever_it_is() {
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
        // In a place, among its own.
        let latest_of = |sessions: &[SessionInfo], place: &Place| {
            latest_in(sessions, place).map(|session| session.id.clone())
        };
        assert_eq!(
            latest_of(&sessions, &Place::default()),
            Some(SessionId::new("4"))
        );
        assert_eq!(latest_of(&sessions, &Place::new("app", "")), None);

        // A session that runs is shown rather than one that is stopped,
        // whichever was started last: a stopped one shows no terminal.
        sessions[3].stopped = true;
        assert_eq!(
            latest(&sessions).map(|session| session.id.as_str()),
            Some("4")
        );
        assert_eq!(
            latest_of(&sessions, &Place::new("app", "fix")),
            Some(SessionId::new("1"))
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
    fn every_worktree_the_daemon_lists_has_its_line_under_its_repository() {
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
        let listed = rows(&sessions, &worktrees);
        assert_eq!(
            listed,
            [
                Row::Terminals,
                Row::Separator,
                repository("app", true),
                line("app", "", Some(0), false),
                line("app", "fix", Some(1), false),
                // No session: it is there to be returned to, or removed.
                line("app", "idle", Some(2), true),
                repository("site", true),
                line("site", "", Some(3), true),
            ]
        );
        // The sessions are not lines: they are the tabs of their place.
        assert_eq!(ids(tabs(&sessions, &Place::new("app", "fix"))), ["1", "4"]);
        assert_eq!(ids(tabs(&sessions, &Place::new("app", ""))), ["3"]);
        assert!(tabs(&sessions, &Place::new("app", "idle")).next().is_none());
        assert_eq!(
            places(&listed),
            [
                Place::default(),
                Place::new("app", ""),
                Place::new("app", "fix"),
                Place::new("app", "idle"),
                Place::new("site", ""),
            ]
        );
        assert!(
            sessions
                .iter()
                .all(|session| is_listed(session, &worktrees))
        );

        assert_eq!(
            rows(&[], &worktrees[..1]),
            [
                Row::Terminals,
                Row::Separator,
                repository("app", true),
                line("app", "", Some(0), true),
            ]
        );
    }

    #[test]
    fn a_place_the_daemon_did_not_list_is_under_its_repository_all_the_same() {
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
                Row::Separator,
                repository("app", true),
                line("app", "", Some(0), false),
                // A worktree the daemon has not told of yet.
                line("app", "new", None, true),
                // A repository it does not list.
                repository("site", false),
                line("site", "fix", None, true),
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
                Row::Separator,
                repository("app", false),
                line("app", "", None, false),
                line("app", "new", None, true),
                repository("site", false),
                line("site", "fix", None, true),
            ]
        );
    }

    #[test]
    fn a_working_tree_is_called_by_its_branch() {
        let on = |name: &str, branch: &str| WorktreeInfo {
            branch: branch.to_owned(),
            ..worktree("app", name)
        };
        let main = Place::new("app", "");
        let attached = Place::new("app", "marmot");
        assert_eq!(name(&main, Some(&on("", "main"))), "main");
        // Its branch was renamed: the worktree keeps its own name, and the
        // list shows the branch.
        assert_eq!(
            name(&attached, Some(&on("marmot", "fix/scroll"))),
            "fix/scroll"
        );
        // On no branch.
        assert_eq!(name(&attached, Some(&on("marmot", ""))), "marmot");
        assert_eq!(name(&main, Some(&on("", ""))), "(no branch)");
        // The daemon did not say.
        assert_eq!(name(&attached, None), "marmot");
        assert_eq!(name(&main, None), "main working tree");

        assert_eq!(heading("app", ""), "app");
        assert_eq!(heading("app", "marmot"), "app / marmot");
        assert!(Place::default().is_loose() && !Place::default().is_attached());
        assert!(!main.is_loose() && !main.is_attached());
        assert!(attached.is_attached());
    }
}
