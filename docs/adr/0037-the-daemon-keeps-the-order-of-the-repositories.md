# ADR-0037: The daemon keeps the order of the repositories

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0018](0018-git-is-the-record-of-worktrees.md),
  [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md)

## Context

The list of the window shows the repositories in the order they were added,
and nothing changes it. On 2026-12-24 the owner asked to move them above one
another. The order they choose has to be the same in the next window.

The daemon keeps the repositories in `repositories.json`, as an array, and
lists them and their worktrees in the order of that array
([ADR-0018](0018-git-is-the-record-of-worktrees.md)). The window keeps what
belongs to it, such as how tabs share the screen, in files of its own
([ADR-0024](0024-the-window-shows-worktrees-with-tabs.md)).

## Decision

**The order of the list is that of the array the daemon keeps.** The file has
no new field and stays at version 1. A repository that is added goes last, as
before.

**A client moves one repository at a time, before another one.**
`MoveRepository` names the repository and the one it goes before, or none for
the end. The daemon changes the array under the lock of the file, and tells
the clients that subscribed as for any other change of its repositories. It
refuses a name it does not know, and then nothing moves.

**In the window a repository is dragged by its name.** Over another one, it
takes its place. The window shows the new order at once, and that of the
daemon once it has answered.

## Consequences

- Every window has the same order, those that are open included, and so do
  `gypaete repo list` and any client to come.
- Two people, or two machines, that share a daemon share the order too.
- Two moves asked at once are both done: each names two repositories, not the
  whole order.
- A daemon from before this decision does not know the request. The window
  says that the repository was not moved, and shows the list as it was.
- The command line shows the order and does not change it.

## Alternatives considered

- **The window keeps the order**, in `window.json`. No request to add, and an
  order for each machine that shows the list. That file is written whole by
  each window: of two that are open, the last one to write would undo what was
  done in the other. The order would also have to be reconciled with the
  repositories each time one is added or forgotten.
- **A request that gives the whole order.** One message for any change. Of two
  clients that ask at once, one undoes what the other did, and a repository
  added meanwhile is missing from it.
- **A position in the request** instead of a name. It means another place when
  the list changed since the client read it.
- **Entries "Move up" and "Move down" in the menu.** They need no gesture to
  be found. The owner prefers to drag.
