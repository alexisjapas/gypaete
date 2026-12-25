# ADR-0053: A branch made on another computer reaches the main branch by git, over the link

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md),
  [ADR-0035](0035-the-daemon-talks-to-remotes.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** Each repository has one computer whose main branch is the one
merges go into: by default the one it was added on first, the laptop for the
owner. A worktree on the desktop is merged there in two moves: the daemon of
that computer fetches its branch from the desktop by git, through the link,
then brings its main branch forward as today. The main branch of the desktop
follows by the same way before a worktree is made there. Until this exists,
a worktree of the desktop is merged on the desktop, and the branch goes
through the remote as today.

## Context

Each computer has its own clone of a repository. A worktree made on the
desktop holds its branch in the clone of the desktop; the main branch the
owner works from is the one of the laptop. The owner asked on 2026-12-25 how
a branch made on the desktop reaches the main branch of the laptop.

What exists, read on 2026-12-25:

- A merge brings the branch of the main working tree forward with `git merge
  --ff-only` to the commit the agent said was ready
  ([ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)), in the same
  repository on the same disk. Everything is found through `git worktree
  list`.
- The daemon pushes a branch to its remote, pulls by fast-forward only, and
  fetches
  ([ADR-0035](0035-the-daemon-talks-to-remotes.md)).
- After a merge, the agents of the worktrees it made late are asked one at a
  time to take it in
  ([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)).

## Decision

**Each repository has a main computer**, whose main working tree is the one
that merges go into. It is the computer the repository was added on first,
and can be changed from the menu of the repository. The other computers make
their worktrees from it and their main branch follows it.

**The link carries git too.** A daemon fetches from the clone of another
computer with `git fetch`, through a remote helper of Gypaete that the link
serves: on the other side, the link runs `git upload-pack` in a repository
its daemon knows, and in no other directory. Nothing is ever pushed into
another computer: each one fetches what it needs. What is fetched goes under
`refs/gypaete/<computer>/`, out of the way of the user's branches and
remotes.

**A worktree of another computer is merged on the main computer.** When it
is ready there ([ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)),
the window offers "Merge" as for any other. The daemon of the main computer
fetches its branch, checks that it has the commit that was said ready, and
brings its main branch forward with `git merge --ff-only`, as today. The
daemon of the other computer is then asked to close the sessions and remove
the worktree, as one answer does today. When the main branch moved on in
between, the worktree is late as any other, and its agent is asked to take
the main branch in
([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)),
after its computer fetched it.

**A worktree is made on another computer from the main branch of the main
computer.** The daemon there fetches it first and brings its own main branch
forward by fast-forward. When its main branch has commits that the main
computer does not, it makes nothing and says so: the owner decides what
becomes of them.

**Before this exists**, a worktree of the desktop is merged on the desktop,
into the main branch of the desktop, by the merge of today, and goes to the
laptop through the remote, with the push and the pull of ADR-0035, which
exist.

## Consequences

- The tests that said a worktree was ready ran on the computer of the
  worktree, on the commit that is merged: the merge is a fast-forward to it,
  wherever main is.
- A merge of a worktree of the desktop costs a fetch over the network first:
  on a local network, the size of what the branch adds.
- Nothing goes through a forge, nothing needs the Internet, and branches that
  are being worked on are not published.
- The main branches of two computers can still part, when someone commits on
  the main branch of the desktop by hand. That is told, not merged by itself.
- The link serves a second protocol, git's own, beside the client protocol.
  It reads repositories only: `upload-pack` and nothing that writes.
- A repository whose main computer is off cannot have a worktree merged, nor
  a worktree made on the other computer, until it answers. A worktree of the
  laptop is merged on the laptop whatever the desktop does.
- Merging several worktrees together
  ([ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md))
  when they are on two computers is left for later; for worktrees of one
  computer that is not the main one, it is left for later as well.

## Alternatives considered

- **Always through the shared remote**: the desktop pushes the branch, the
  laptop fetches it. It exists today, nothing to write. It needs a remote and
  the Internet for each merge, publishes every branch that is merged, and a
  repository without a remote has no way at all. It is what is used until
  this exists.
- **Merging where the worktree is, then bringing the main branches in step
  both ways.** The merge of today, unchanged. There would be two main branches
  that both move, and either can get ahead of the other: the one the owner
  works from is no longer the one merges go into.
- **Pushing into the other computer** (`git push` to its clone). One move
  instead of two. It writes into a repository where agents work, and a push
  into a checked out branch is refused by git unless it is told otherwise.
- **A shared file system** (NFS, sshfs) holding one clone for both. One
  repository, nothing to carry. Git is slow on such file systems, its locks
  are not reliable there, and a laptop away from home loses its repository.
- **Bundles of git** (`git bundle`) written on one side and read on the
  other. No helper to write; a file still has to be carried, which is what
  the link does.

## References

- [git-remote-helpers](https://git-scm.com/docs/gitremote-helpers) and
  [git-upload-pack](https://git-scm.com/docs/git-upload-pack).
- [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0052](0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md).
