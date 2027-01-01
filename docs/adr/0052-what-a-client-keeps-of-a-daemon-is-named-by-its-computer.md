# ADR-0052: What a client keeps of a daemon is named by its computer, and a repository is the same on two computers when it has the same first commit

- Status: Accepted
- Date: 2026-12-25
- Note: since 2027-01-01 the main working tree of another computer always has
  its line in the window, and no longer only when the two main branches parted:
  work is started there
- Refines: [ADR-0018](0018-git-is-the-record-of-worktrees.md),
  [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md),
  [ADR-0041](0041-the-daemon-keeps-the-order-of-the-worktrees.md),
  [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** Each daemon keeps numbering its sessions, questions and
proposals as it does. The window, the icon and the command line name each of
them by the computer it comes from as well. A repository that two computers
know is shown once when both have the same first commit; its worktrees of
another computer end with the name of that computer, below those of this one. What runs inside a
session still talks to the daemon of its own computer only.

## Context

The owner decided on 2026-12-24 that a repository present on both computers
is shown once, that its worktrees say which computer they are on, that those
of a computer that does not answer are grayed in their last known state, and
that a task starts on the computer of the window unless another is chosen
from a small arrow beside the button.

What only one daemon makes unique, read in the code on 2026-12-25:

- Sessions are numbered from 1 by each daemon (`next-session`). Questions
  and points to follow share a counter that starts at 1. Proposals and
  handovers start from the time in milliseconds.
- The name of a repository is unique among those of one daemon, and is made
  from the name of its directory. The name of a worktree is the name of its
  directory.
- The window keys by session what was read, what was looked at, the views,
  the drags and the selection; by repository and worktree names the
  layouts and what was reviewed; by number the proposals that were unfolded
  and the drafts of answers. `window.json` keeps several of these, the icon
  keeps sessions in `tray.memory`, and notifications are tagged by session.
- `gypaete ask`, `propose`, `ready`, `follow` and `hook` run inside a
  session, and find the daemon of that session by `GYPAETE_RUNTIME_DIR`.
- What a client sends with a new session is from its own computer: the
  directory, the environment, the `PATH` for the list of agents, the folder
  of a repository to add.

## Decision

**A computer is named by the user and known by its key**
([ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)). The
computer of the client is "this computer"; it has no name to give.

**The daemons do not change their numbers.** A client names what a daemon
tells it by the computer as well: a session is a computer and a number, and
so are a question, a proposal and a handover. In `window.json`, in the memory
of the icon and in the tags of notifications, an entry without a computer is
of this computer, so that what was kept before stays readable.

**A repository is the same on two computers when the first commit of its
history is the same**: a commit with no parent that the main branches of both
go back to. A history that merged others has several such commits, and one in
common is enough. The daemon tells them with each repository it lists, and keeps it in
`repositories.json` when the repository is added: it does not change unless
the history is written again. The window shows such repositories once, under
the name this computer gives it, with its worktrees of every computer. A
repository that only another computer knows is shown as one of its own, with
its computer.

**The window shows where a worktree is as the owner chose on drawings on
2026-12-25.** A worktree of another computer ends its line with a small label,
the name of that computer; one of this computer has none. Under a repository
the worktrees are sorted by computer: those of this computer first, those of
the others below, each computer together. Within one computer they keep the
order its daemon keeps
([ADR-0041](0041-the-daemon-keeps-the-order-of-the-worktrees.md)); a worktree
is not dragged from one computer to another. The main working tree shown is
the one of this computer; the one of another computer is shown only when the
two main branches parted
([ADR-0053](0053-each-computer-merges-into-its-own-main-branch.md)). The
computer of a new task is chosen from an arrow beside the "+" of the
repository, the "+" alone starting it here.

**A task starts on the computer of the window**, unless another one is
chosen from the arrow beside the button. It is asked of the daemon of that
computer, with the name of the repository and of the branch, and nothing of
this computer: no directory, no environment, no `PATH`. The agents offered
there are those its daemon lists
([ADR-0025](0025-the-daemon-knows-which-agents-are-offered.md)). The
proposals of [ADR-0042](0042-a-proposal-says-what-it-runs-with.md) gain the
computer behind the same arrow, as the owner expected on 2026-12-24.

**What runs inside a session talks to the daemon of its computer only.**
`gypaete ask`, `propose`, `ready`, `follow` and `hook` do not change: the
window gathers what waits on every computer. `gypaete propose` lists the
agents and worktrees of its own computer; passing a request to an agent of
another computer is left for later.

**The command line** takes `--computer <name>` before its command, which
connects through the socket of that computer
([ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)).
Without it, it is this computer, as today.

**The icon counts and tells for every computer**, through the link, once the
window does. "Stop everything" stops this computer.

## Consequences

- For the names, nothing changes in the protocol, in the daemons nor in
  their files. The first commits are a field added to what a listing says of
  a repository, which an older client ignores. The work is in the clients, and the largest part in the window, whose
  list, tabs, drags and saved state each gain a computer.
- A repository that was cloned on both computers is shown once without asking
  anything. One that was not cloned from the other, with a history of its own,
  is shown twice, which is right: it is not the same repository.
- Two repositories that share their first commit, such as a fork and its
  origin added on the same computer, would both match a repository of the
  other computer. The window then matches each to the one of the same name,
  and shows apart what is left.
- Listing a repository costs one more run of git, once, when it is added; a
  repository added before this is asked once, by the next daemon.
- A session whose agent asks a question on the desktop waits there, kept on
  disk by its daemon, whether the laptop is connected or not.
- Passing a request from an agent on one computer to an agent on another,
  and merging worktrees of two computers together
  ([ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md)),
  are not covered.

## Alternatives considered

- **Identifiers unique everywhere**, such as random ones, in every daemon.
  Nothing to name by computer in the clients. Every file and many messages
  would change, and the numbers the user reads, "session 4", would become
  long. A daemon never refers to the session of another daemon, so a name
  given by the client is enough.
- **The same repository by its name.** Nothing to compute. Names come from
  directories, and two clones in directories of different names would be
  two repositories, while two projects that happen to have the same
  directory name would be one.
- **The same repository by the address of its remote.** Readable, and it is
  what the forge says. A repository without a remote would match nothing,
  and one with several remotes would have to choose.
- **The user says which repositories are the same.** Exact. One more thing to
  do for each repository, for a case the first commit settles.

## References

- [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
  [ADR-0053](0053-each-computer-merges-into-its-own-main-branch.md).
- What the window keys by session and by number:
  `crates/gypaete-desktop/src/workspace.rs` (struct `Workspace`),
  `crates/gypaete-desktop/src/left.rs` (`window.json`),
  `crates/gypaete-desktop/src/drafts.rs`.
