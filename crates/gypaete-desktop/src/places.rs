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

use std::collections::HashMap;
use std::path::Path;

use gpui::Pixels;

use gypaete_client::{SessionId, SessionInfo, WorktreeInfo, worktree_label};

use crate::computers;
use crate::zoom::px;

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
        computers::bare(&self.repository).is_empty()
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
    /// Stands for the worktrees of the repository above that are finished,
    /// when there are several. Those that are shown all the same follow.
    Finished {
        repository: String,
        places: Vec<Place>,
        /// None of them follows.
        last: bool,
    },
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
    /// No other working tree of the repository follows on its computer: where
    /// what ties the attached worktrees to the main one ends.
    pub(crate) last: bool,
    /// Where it is among the lines of a merge that is under way, if it is
    /// one of them.
    pub(crate) merge: Option<InMerge>,
}

/// The lines of a merge that is under way (ADR 0044): that of the folder
/// where worktrees are put together, then those of the worktrees, which are
/// drawn under it for as long as it lasts. Their own order is not changed:
/// they are back at their place once it is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InMerge {
    /// The line of the folder, rather than one of a worktree.
    pub(crate) folder: bool,
    /// No other worktree of the merge follows. That of a folder without
    /// one under it is the last.
    pub(crate) last: bool,
    /// A worktree that is not being merged follows.
    pub(crate) others_follow: bool,
}

/// Puts the folder where worktrees are put together right under the main
/// working tree of its repository, wherever the daemon listed it.
pub(crate) fn merges_first(worktrees: &mut Vec<WorktreeInfo>) {
    let (merges, mut others): (Vec<_>, Vec<_>) = std::mem::take(worktrees)
        .into_iter()
        .partition(|worktree| worktree.together.is_some());
    for merge in merges {
        let main = others
            .iter()
            .position(|known| known.repository == merge.repository);
        others.insert(main.map_or(others.len(), |main| main + 1), merge);
    }
    *worktrees = others;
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

/// How many worktrees a folded list shows next to each other.
pub(crate) const ACROSS: usize = 2;
/// How many rows of them a folded list shows under the main working tree of
/// a repository, when it has more: the last one says how many others there
/// are. The repository that is open can have more than that, and the others
/// less.
const ROWS: usize = 4;
const STACKED: usize = ROWS * ACROSS;
/// How much of a folded list the repository that is open can take.
const MOST_FOR_THE_OPEN: f32 = 2. / 3.;

/// A repository of a folded list.
pub(crate) struct Stack {
    /// How little each of its lines can be left out, as [`that_fit`] wants
    /// it.
    pub(crate) ranks: Vec<u8>,
    /// It has the place that is shown.
    pub(crate) open: bool,
}

/// Which lines of each repository a folded list shows, when it is `room`
/// high. The one that is open has all of its own, up to two thirds of the
/// room, and the others share what it leaves. `height` tells how high the
/// repository at an index is with so many lines, the one that says how many
/// are left out being one.
pub(crate) fn share_the_room(
    stacks: &[Stack],
    room: Pixels,
    height: impl Fn(usize, usize) -> Pixels,
) -> Vec<Vec<usize>> {
    let high = |at: usize, shown: &[usize]| {
        let left_out = shown.len() < stacks[at].ranks.len();
        height(at, shown.len() + usize::from(left_out))
    };
    let of_open = |at: usize, ranks: &[u8]| {
        (STACKED + 1..ranks.len())
            .rev()
            .map(|stacked| that_fit(ranks, stacked))
            .find(|shown| high(at, shown) <= room * MOST_FOR_THE_OPEN)
            .unwrap_or_else(|| that_fit(ranks, STACKED))
    };
    let with = |stacked: usize| -> Vec<Vec<usize>> {
        let stacks = stacks.iter().enumerate();
        stacks
            .map(|(at, stack)| match stack.open {
                true => of_open(at, &stack.ranks),
                false => that_fit(&stack.ranks, stacked),
            })
            .collect()
    };
    let fits = |shown: &Vec<Vec<usize>>| {
        let heights = shown.iter().enumerate().map(|(at, shown)| high(at, shown));
        heights.fold(px(0.), |sum, height| sum + height) <= room
    };
    // With the least of each the list scrolls, if that is still too much.
    (2..=ROWS)
        .rev()
        .map(|rows| with(rows * ACROSS))
        .find(fits)
        .unwrap_or_else(|| with(ACROSS))
}

/// Which lines of a repository a folded list shows, in their order, given
/// how little each can be left out: the first line, all those of rank 0, and
/// then as many as there is room for, the lowest ranks first. There is room
/// for `stacked` under the first line, with the one that says how many are
/// left out.
fn that_fit(ranks: &[u8], stacked: usize) -> Vec<usize> {
    if ranks.len() <= 1 + stacked {
        return (0..ranks.len()).collect();
    }
    let mut attached: Vec<usize> = (1..ranks.len()).collect();
    attached.sort_by_key(|at| ranks[*at]);
    let needed = attached.iter().filter(|at| ranks[**at] == 0).count();
    attached.truncate(needed.max(stacked - 1));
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
#[cfg(test)]
pub(crate) fn rows(sessions: &[SessionInfo], worktrees: &[WorktreeInfo]) -> Vec<Row> {
    rows_with(sessions, worktrees, &HashMap::new())
}

/// The same, where a repository of another computer that is one of this
/// computer is shown under it (ADR 0052): `same` names those, from the name
/// the window gives them to the one this computer gives. Its worktrees come
/// under those of this computer, as `worktrees` has them, its main working
/// tree first. What is in no repository on another computer has its line
/// under that of this one.
pub(crate) fn rows_with(
    sessions: &[SessionInfo],
    worktrees: &[WorktreeInfo],
    same: &HashMap<String, String>,
) -> Vec<Row> {
    /// A repository with its places, and where the daemon listed each.
    struct Repository<'a> {
        name: &'a str,
        listed: bool,
        places: Vec<(Place, Option<usize>)>,
    }
    fn shown_as<'a>(same: &'a HashMap<String, String>, name: &'a str) -> &'a str {
        same.get(name).map_or(name, String::as_str)
    }

    // In the order they are shown.
    let mut repositories: Vec<Repository<'_>> = Vec::new();
    for (index, worktree) in worktrees.iter().enumerate() {
        let place = Place::of_worktree(worktree);
        let name = shown_as(same, &worktree.repository);
        let place = (place, Some(index));
        match repositories.iter_mut().find(|known| known.name == name) {
            Some(known) => known.places.push(place),
            None => repositories.push(Repository {
                name,
                listed: true,
                places: vec![place],
            }),
        }
    }
    let mut loose: Vec<Place> = Vec::new();
    for session in sessions {
        if session.repository.is_empty() {
            continue;
        }
        let place = Place::of(session);
        if place.is_loose() {
            if !loose.contains(&place) {
                loose.push(place);
            }
            continue;
        }
        let name = shown_as(same, &session.repository);
        let known = repositories.iter().position(|known| known.name == name);
        let index = known.unwrap_or_else(|| {
            repositories.push(Repository {
                name,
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
    let count = loose.len();
    rows.extend(loose.into_iter().enumerate().map(|(at, place)| {
        Row::Worktree(Line {
            place,
            listed: None,
            last: at + 1 == count,
            merge: None,
        })
    }));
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
        // Each computer has a tree of its own, from its main working tree.
        for places in by_computer(places) {
            let (places, merged) = under_the_merge(places, worktrees);
            let count = places.len();
            let lines = places.into_iter().enumerate();
            rows.extend(lines.map(|(index, (place, listed))| {
                let merge = merged.as_ref().and_then(|merged| {
                    let at = index.checked_sub(merged.start)?;
                    (at < merged.lines).then_some(InMerge {
                        folder: at == 0,
                        last: at + 1 == merged.lines,
                        others_follow: merged.start + merged.lines < count,
                    })
                });
                Row::Worktree(Line {
                    place,
                    listed,
                    last: index + 1 == count,
                    merge,
                })
            }));
        }
    }
    rows
}

/// The places of a repository, those of each computer together, in the order
/// the computers come.
fn by_computer(places: Vec<(Place, Option<usize>)>) -> Vec<Vec<(Place, Option<usize>)>> {
    let mut computers: Vec<Vec<(Place, Option<usize>)>> = Vec::new();
    for place in places {
        let of =
            |known: &(Place, _)| computers::computer_of(&known.0.repository).map(str::to_owned);
        match computers
            .iter_mut()
            .find(|known| of(&known[0]) == of(&place))
        {
            Some(known) => known.push(place),
            None => computers.push(vec![place]),
        }
    }
    computers
}

/// Where the lines of a merge are among those of a repository.
struct Merged {
    /// That of its folder.
    start: usize,
    /// How many there are, the folder and the worktrees.
    lines: usize,
}

/// Puts the worktrees that a merge of a repository puts together right under
/// its folder, in the order they have.
fn under_the_merge(
    places: Vec<(Place, Option<usize>)>,
    worktrees: &[WorktreeInfo],
) -> (Vec<(Place, Option<usize>)>, Option<Merged>) {
    let together = |listed: &Option<usize>| {
        let worktree = listed.and_then(|listed| worktrees.get(listed))?;
        worktree.together.as_ref()
    };
    let found = places.iter().enumerate();
    let Some((folder, merge)) = found
        .into_iter()
        .find_map(|(at, (_, listed))| Some((at, together(listed)?)))
    else {
        return (places, None);
    };
    let is_member = |place: &Place| {
        let mut members = merge.members.iter();
        place.is_attached() && members.any(|member| member.name == place.worktree)
    };
    let (members, mut others): (Vec<_>, Vec<_>) = places
        .into_iter()
        .enumerate()
        .partition(|(at, (place, _))| *at != folder && is_member(place));
    // What was above the folder is still above it.
    let start = others.iter().position(|(at, _)| *at == folder);
    let start = start.unwrap_or_default();
    let lines = members.len() + 1;
    others.splice(start + 1..start + 1, members);
    let places = others.into_iter().map(|(_, place)| place).collect();
    (places, Some(Merged { start, lines }))
}

/// The repositories the daemon listed, in its order, which is that of the
/// list.
pub(crate) fn repositories(worktrees: &[WorktreeInfo]) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for worktree in worktrees {
        if !names.contains(&worktree.repository.as_str()) {
            names.push(&worktree.repository);
        }
    }
    names
}

/// Puts the worktrees of a repository before those of another one, or after
/// all the others when `before` is empty, as the daemon does with the
/// repositories themselves.
pub(crate) fn reorder(worktrees: &mut Vec<WorktreeInfo>, repository: &str, before: &str) {
    if repository == before {
        return;
    }
    let (moved, mut others): (Vec<_>, Vec<_>) = std::mem::take(worktrees)
        .into_iter()
        .partition(|worktree| worktree.repository == repository);
    let to = others
        .iter()
        .position(|worktree| worktree.repository == before)
        .unwrap_or(others.len());
    others.splice(to..to, moved);
    *worktrees = others;
}

/// The worktrees of a repository that the daemon listed, in its order,
/// without the main working tree nor the folder where some are put together.
pub(crate) fn attached<'a>(worktrees: &'a [WorktreeInfo], repository: &str) -> Vec<&'a str> {
    let known = worktrees
        .iter()
        .filter(|worktree| worktree.repository == repository && !worktree.name.is_empty())
        .filter(|worktree| worktree.together.is_none());
    known.map(|worktree| worktree.name.as_str()).collect()
}

/// Puts a worktree before another one of its repository, or after all of
/// them when `before` is empty, as the daemon does.
pub(crate) fn reorder_attached(worktrees: &mut Vec<WorktreeInfo>, moved: &Place, before: &str) {
    let at = |worktrees: &[WorktreeInfo], place: &Place| {
        let mut places = worktrees.iter().map(Place::of_worktree);
        places.position(|known| known == *place)
    };
    if !moved.is_attached() || moved.worktree == before {
        return;
    }
    let Some(from) = at(worktrees, moved) else {
        return;
    };
    let worktree = worktrees.remove(from);
    let to = (!before.is_empty())
        .then(|| at(worktrees, &Place::new(&moved.repository, before)))
        .flatten();
    let end = || {
        let last = worktrees
            .iter()
            .rposition(|known| known.repository == moved.repository);
        last.map_or(from, |last| last + 1)
    };
    let to = to.unwrap_or_else(end);
    worktrees.insert(to, worktree);
}

/// The places of the list, from its first line to its last.
pub(crate) fn places(rows: &[Row]) -> Vec<Place> {
    rows.iter()
        .filter_map(|row| match row {
            Row::Terminals => Some(Place::default()),
            Row::Worktree(line) => Some(line.place.clone()),
            Row::Separator | Row::Repository { .. } | Row::Finished { .. } => None,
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
    worktree_label(&place.worktree, worktree)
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
pub(crate) mod tests {
    use gypaete_client::{Status, Together};
    use gypaete_term::GridSize;

    use super::*;

    #[test]
    fn a_merge_is_shown_right_under_the_main_working_tree() {
        let worktree = |repository: &str, name: &str| WorktreeInfo {
            repository: repository.to_owned(),
            name: name.to_owned(),
            ..WorktreeInfo::default()
        };
        let mut listed = vec![
            worktree("app", ""),
            worktree("app", "fix"),
            WorktreeInfo {
                together: Some(Together::default()),
                ..worktree("app", "merging..together")
            },
            worktree("site", ""),
        ];
        merges_first(&mut listed);
        let names: Vec<_> = listed
            .iter()
            .map(|known| (known.repository.as_str(), known.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("app", ""),
                ("app", "merging..together"),
                ("app", "fix"),
                ("site", "")
            ]
        );
    }

    #[test]
    fn the_worktrees_of_a_merge_are_listed_under_it_and_keep_their_order() {
        let worktree = |name: &str| WorktreeInfo {
            repository: "app".to_owned(),
            name: name.to_owned(),
            ..WorktreeInfo::default()
        };
        let member = |name: &str| gypaete_client::TogetherMember {
            name: name.to_owned(),
            ..Default::default()
        };
        let mut listed = vec![
            worktree(""),
            worktree("fix"),
            worktree("tabs"),
            worktree("docs"),
            worktree("tray"),
            WorktreeInfo {
                together: Some(Together {
                    members: vec![member("tabs"), member("tray")],
                    ..Together::default()
                }),
                ..worktree("merging..together")
            },
        ];
        merges_first(&mut listed);
        let before: Vec<String> = listed.iter().map(|known| known.name.clone()).collect();
        let lines: Vec<(String, Option<InMerge>)> = rows(&[], &listed)
            .into_iter()
            .filter_map(|row| match row {
                Row::Worktree(line) => Some((line.place.worktree, line.merge)),
                _ => None,
            })
            .collect();
        let merge = |folder, last| {
            Some(InMerge {
                folder,
                last,
                others_follow: true,
            })
        };
        assert_eq!(
            lines,
            [
                (String::new(), None),
                ("merging..together".to_owned(), merge(true, false)),
                ("tabs".to_owned(), merge(false, false)),
                ("tray".to_owned(), merge(false, true)),
                ("fix".to_owned(), None),
                ("docs".to_owned(), None),
            ]
        );
        // What the daemon listed is as it was.
        let after: Vec<String> = listed.iter().map(|known| known.name.clone()).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_folded_list_leaves_out_what_matters_least() {
        let that_fit = |ranks: &[u8]| that_fit(ranks, 4);
        assert_eq!(that_fit(&[]), Vec::<usize>::new());
        assert_eq!(that_fit(&[5]), [0]);
        assert_eq!(that_fit(&[5, 5, 5, 5, 5]), [0, 1, 2, 3, 4]);
        // One more, and the last of the four says how many are left out.
        assert_eq!(that_fit(&[5, 5, 5, 5, 5, 5]), [0, 1, 2, 3]);
        assert_eq!(that_fit(&[5, 5, 2, 5, 1, 0]), [0, 2, 4, 5]);
        // What waits is never left out.
        assert_eq!(that_fit(&[5, 0, 0, 1, 0, 0, 5]), [0, 1, 2, 4, 5]);
    }

    #[test]
    fn the_open_repository_has_what_it_needs_and_the_others_share_the_rest() {
        // How many lines of each are shown, when a row is ten high.
        let shown = |lines: &[usize], open: usize, room: f32| -> Vec<usize> {
            let stacks: Vec<Stack> = lines
                .iter()
                .enumerate()
                .map(|(at, lines)| Stack {
                    ranks: vec![5; *lines],
                    open: at == open,
                })
                .collect();
            let shared = share_the_room(&stacks, px(room), |_, lines| {
                px(10. * (1 + (lines - 1).div_ceil(ACROSS)) as f32)
            });
            shared.iter().map(Vec::len).collect()
        };
        // There is room: all of the open one, and of the others the main
        // working tree, seven, and how many are left out.
        assert_eq!(shown(&[1, 11, 11, 4], 1, 1000.), [1, 11, 8, 4]);
        assert_eq!(shown(&[1, 11, 11, 4], 2, 1000.), [1, 8, 11, 4]);
        assert_eq!(shown(&[1, 11, 11, 4], 0, 1000.), [1, 8, 8, 4]);
        // Less, and the others give way, down to one row under the first.
        assert_eq!(shown(&[1, 11, 11, 4], 1, 150.), [1, 11, 8, 4]);
        assert_eq!(shown(&[1, 11, 11, 4], 1, 140.), [1, 11, 6, 4]);
        assert_eq!(shown(&[1, 11, 11, 4], 1, 130.), [1, 11, 4, 4]);
        assert_eq!(shown(&[1, 11, 11, 4], 1, 120.), [1, 11, 2, 2]);
        // It never has more than two thirds: ten rows under the first, and
        // the last one of them says how many are left out.
        assert_eq!(shown(&[1, 40, 2], 1, 165.), [1, 20, 2]);
        // Nor less than the others have when there is room.
        assert_eq!(shown(&[1, 40, 11], 1, 30.), [1, 8, 2]);
        assert_eq!(shown(&[], 0, 30.), Vec::<usize>::new());
    }

    #[test]
    fn a_repository_goes_before_another_with_its_worktrees() {
        let listed = [("a", ""), ("a", "x"), ("b", ""), ("c", ""), ("c", "y")];
        let moved = |repository: &str, before: &str| {
            let mut worktrees = listed.map(|(of, name)| worktree(of, name)).to_vec();
            reorder(&mut worktrees, repository, before);
            assert_eq!(worktrees.len(), listed.len());
            let names = worktrees.iter().map(|worktree| worktree.name.as_str());
            let names: Vec<&str> = names.filter(|name| !name.is_empty()).collect();
            (repositories(&worktrees).concat(), names.concat())
        };
        let order = |repositories: &str, names: &str| (repositories.to_owned(), names.to_owned());
        assert_eq!(moved("c", "a"), order("cab", "yx"));
        assert_eq!(moved("a", "c"), order("bac", "xy"));
        assert_eq!(moved("a", ""), order("bca", "yx"));
        assert_eq!(moved("b", "b"), order("abc", "xy"));
        assert_eq!(moved("d", "a"), order("abc", "xy"));
    }

    #[test]
    fn a_worktree_goes_before_another_of_its_repository() {
        let listed = [
            ("a", ""),
            ("a", "x"),
            ("a", "y"),
            ("a", "z"),
            ("b", ""),
            ("b", "x"),
        ];
        let moved = |repository: &str, name: &str, before: &str| {
            let mut worktrees = listed.map(|(of, name)| worktree(of, name)).to_vec();
            reorder_attached(&mut worktrees, &Place::new(repository, name), before);
            assert_eq!(repositories(&worktrees), ["a", "b"]);
            assert_eq!(worktrees[0].name, "", "the main one is the first");
            assert_eq!(attached(&worktrees, "b"), ["x"]);
            assert_eq!(worktrees.len(), listed.len());
            attached(&worktrees, "a").concat()
        };
        assert_eq!(moved("a", "z", "x"), "zxy");
        assert_eq!(moved("a", "x", "z"), "yxz");
        assert_eq!(moved("a", "x", ""), "yzx");
        assert_eq!(moved("a", "y", "y"), "xyz");
        // The last one of the list, one that is not there, and the main one.
        assert_eq!(moved("b", "x", ""), "xyz");
        assert_eq!(moved("a", "w", "x"), "xyz");
        assert_eq!(moved("a", "", "z"), "xyz");
    }

    pub(crate) fn session(id: &str, created: u64, repository: &str, worktree: &str) -> SessionInfo {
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
            background_tasks: 0,
            model: String::new(),
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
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
            merge: None,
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
    fn each_computer_has_its_main_working_tree_above_its_worktrees() {
        let worktrees = [
            worktree("app", ""),
            worktree("app", "fix"),
            worktree("desktop/app", ""),
            worktree("desktop/app", "idle"),
            worktree("laptop/app", ""),
        ];
        let same = ["desktop/app", "laptop/app"]
            .map(|name| (name.to_owned(), "app".to_owned()))
            .into();
        // No session runs on any of them.
        assert_eq!(
            rows_with(&[], &worktrees, &same),
            [
                Row::Terminals,
                Row::Separator,
                repository("app", true),
                line("app", "", Some(0), false),
                line("app", "fix", Some(1), true),
                line("desktop/app", "", Some(2), false),
                line("desktop/app", "idle", Some(3), true),
                line("laptop/app", "", Some(4), true),
            ]
        );
        // A session where the daemon of this computer listed nothing yet is
        // with the others of this computer.
        let sessions = [session("1", 10, "app", "new")];
        let rows = rows_with(&sessions, &worktrees, &same);
        assert_eq!(rows[4], line("app", "fix", Some(1), false));
        assert_eq!(rows[5], line("app", "new", None, true));
        assert_eq!(rows[6], line("desktop/app", "", Some(2), false));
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
