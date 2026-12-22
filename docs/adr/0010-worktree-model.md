# ADR-0010: Worktree model

- Status: Accepted
- Date: 2026-12-22

## Context

Several agents working on one repository at the same time must not edit the
same files. Git worktrees are the standard answer: `git worktree add` creates
an additional working directory attached to the same repository, checked out on
its own branch. All worktrees share one object store, so creating one is fast
and costs no extra clone.

A worktree isolates tracked files only:

- Untracked and ignored files are not copied. A new worktree has no `.env`, no
  installed dependencies and no build output.
- Ports, databases, containers and global caches remain shared between
  worktrees.
- A branch can be checked out in only one worktree at a time.
- Build output is per worktree. For a Rust project, each worktree gets its own
  `target/` directory.

The target usage is a handful of agents on long tasks, on the owner's own
machines.

## Decision

One task = one worktree = one branch = one main agent. Additional terminals can
be opened in the same worktree.

Each repository declares a setup script. Gypaete runs it after creating a
worktree, to copy or generate local files, install dependencies and prepare
the environment.

Gypaete creates worktrees in a directory it manages, outside the main checkout,
and removes them on request. It refuses to remove a worktree with uncommitted
changes unless told to.

There is no container or virtual machine isolation in v1.

The recommended way to give each worktree its environment is a development
shell loaded by direnv, which on NixOS means a flake.

## Consequences

- Agents cannot overwrite each other's files, and each task maps to a branch
  that can be reviewed and merged on its own.
- A worktree is unusable until its setup script has run. The script is
  per-repository work for the user, and its failures must be shown clearly.
- Collisions on shared resources are not prevented. Two agents starting the
  same server on the same port will conflict. The setup script can assign
  distinct ports; nothing enforces it.
- Disk use and cold builds grow with the number of worktrees, especially for
  Rust projects. Sharing a target directory or a compiler cache is left to the
  setup script.
- An agent has the user's full access to the machine. The worktree is a
  convention, not a sandbox.

## Alternatives considered

- **Several agents in one checkout.** Nothing to manage. Rejected: concurrent
  edits conflict, and changes from different tasks cannot be told apart.
- **A full clone per task.** Complete separation of git state. Slower, uses
  more disk, and branches must be pushed and fetched between clones.
- **A container or virtual machine per task.** Real isolation of ports,
  services and the filesystem. Much heavier to build and to use; deferred
  until there is evidence that worktrees with setup scripts are not enough.
- **Several agents sharing one worktree by design.** Useful for a reviewer
  alongside an author. Not the default; extra terminals in a worktree cover
  the simple cases.

## References

- [git-worktree documentation](https://git-scm.com/docs/git-worktree)
