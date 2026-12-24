# ADR-0041: The daemon keeps the order of the worktrees

- Status: Proposed
- Date: 2026-12-24
- Refines: [ADR-0018](0018-git-is-the-record-of-worktrees.md),
  [ADR-0037](0037-the-daemon-keeps-the-order-of-the-repositories.md)

## Context

Under each repository, the list of the window shows the main working tree and
then the other worktrees, in the order the daemon lists them in, which is that
of git. Git 2.56.1 was seen to list them by the path of their directory, so
that a new worktree lands among the others according to its name.

On 2026-12-24 the owner answered, about that order: "I move them, nothing
moves by itself". They asked that a worktree be dragged as repositories are
since [ADR-0037](0037-the-daemon-keeps-the-order-of-the-repositories.md), that
the main working tree stay first, that a new worktree go last, that the order
outlast a restart, and that a worktree that is removed leave nothing.

[ADR-0018](0018-git-is-the-record-of-worktrees.md) has the daemon store no
worktree: git says which there are, and there is nothing to reconcile with it.
Git has no order to keep. ADR-0037 keeps that of the repositories as the order
of the array in `repositories.json`, without a new field.

## Decision

**Each repository of `repositories.json` has the names of its worktrees, in
their order.** The new field is `worktrees`, an array of names, without the
main working tree, which is always first. It says in which order they are
listed and never which there are: that is still asked of git each time.

**A worktree that has no place goes last, and is given one.** One that Gypaete
makes is written at the end when it is made. One that was made with git is
written at the end when it is first listed. So nothing moves later because
another worktree was made.

**A name goes away with its worktree**: when Gypaete removes it, when a
listing shows that git no longer has it, and with its repository when that one
is forgotten. A worktree that is made again under the same name is a new one.

**A client moves one worktree at a time, before another one of the same
repository**, with `MoveWorktree`, as `MoveRepository` does for repositories.
The main working tree is refused, and so is a name git does not list.

**In the window a worktree is dragged by its line, or by its square in the
folded list.** Over another one of its repository it takes its place, over the
main working tree it goes first, and in another repository it has no place. A
drag that ends on the line it began on, without having been over another
place, is a click: GPUI begins a drag after two pixels, and a click on a
worktree would else be lost when the hand moves.

## Consequences

- Every window and `gypaete worktree list` have the same order, and it
  outlasts the daemon. The first order of the worktrees that exist today is
  the one they are listed in now: nothing moves on the day this is installed.
- The daemon now keeps something about worktrees that can be out of date. It
  can only be wrong about the order. It is put right by the next listing.
- A listing, which only read until now, writes the file when a worktree was
  made or removed with git. When it cannot, or while another worktree is being
  made or removed, it answers with the right order and leaves the writing to
  the next one.
- The worktrees that a merge made late are asked in the order of the list
  ([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)):
  the user now chooses it.
- The file stays at version 1, so that an older Gypaete still reads it. One
  that changes the list of repositories writes it without the new field, and
  the order of the worktrees is lost.
- A daemon from before this decision does not know the request. The window
  says that the worktree was not moved, and shows the list as it was.
- Two worktrees of a repository whose directories have the same name share a
  place, as they already share a name everywhere else.
- The folded list still leaves out the worktrees that matter least when there
  is no room for all: that changes which are seen, not their order.
- The command line shows the order and does not change it.

## Alternatives considered

- **The time each worktree was made**, read from the files of git. Nothing to
  store for a new one to go last. It keeps no order the user chose, and relies
  on files of git that a copy or a repair of the repository can touch.
- **A file of its own**, as `ready.json`. An older Gypaete would not lose it.
  It would have to be cleared when a repository is forgotten, and a second
  lock taken with the first.
- **Version 2 of `repositories.json`.** Nothing would be lost by an older
  Gypaete, which would refuse the whole list: no repository at all, for the
  sake of an order.
- **The paths of the worktrees instead of their names.** They tell apart two
  directories of the same name. They change when a repository is moved, and the
  order would be lost with them.
- **Only what the user moved is written.** Less to keep. A worktree that was
  never moved would still land according to its name, among those that were.
- **The window keeps the order**, or **a request gives the whole of it**: put
  aside for the reasons ADR-0037 gives.
