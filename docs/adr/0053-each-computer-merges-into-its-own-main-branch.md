# ADR-0053: Each computer merges into its own main branch, and the main branches follow each other by git over the link

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md),
  [ADR-0035](0035-the-daemon-talks-to-remotes.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** A worktree is merged on the computer it is on, into the main
branch of that computer, as today, whichever window asks for it. Whenever
the two computers are connected, each one fetches the main branch of the
other by git, through the link, and brings its own forward when that loses
nothing. So the two main branches are the same while the computers are
together. When each one merged something while they were apart, the window
says that the two main branches parted, and one is merged into the other on
request, as a late worktree is. Until this exists, the main branches meet
through the remote, as today.

## Context

Each computer has its own clone of a repository. A worktree made on the
desktop holds its branch in the clone of the desktop. The owner asked on
2026-12-25 how a branch made on the desktop reaches the main branch of the
laptop, and said the same day that both computers are equal: each must work
alone, with its own window, and each must start work on the other, back and
forth. Neither can be the one whose main branch is the reference: the laptop
is often away, and the desktop is sometimes off.

What exists, read on 2026-12-25:

- A merge brings the branch of the main working tree forward with `git merge
  --ff-only` to the commit the agent said was ready
  ([ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)), in the same
  repository on the same disk. Everything is found through `git worktree
  list`.
- The daemon pushes a branch to its remote, pulls by fast-forward only, and
  fetches ([ADR-0035](0035-the-daemon-talks-to-remotes.md)).
- After a merge, the agents of the worktrees it made late are asked one at a
  time to take it in
  ([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)).

## Decision

**A worktree is merged on its own computer**, into the main branch of that
computer, by the merge of today. "Merge" in the window of the other computer
asks the daemon of the worktree's computer: the tests that said it was ready
ran there, on the commit that is merged.

**The link carries git too.** A daemon fetches from the clone of the other
computer with `git fetch`, through a remote helper of Gypaete that the link
serves: on the other side, the link runs `git upload-pack` in a repository
its daemon knows, and in no other directory. Nothing is ever pushed into the
other computer: each one fetches what it needs. What is fetched goes under
`refs/gypaete/<computer>/`, out of the way of the user's branches and
remotes.

**The main branches follow each other while the computers are connected.**
When the main branch of a repository moves on one computer, by a merge or
otherwise, its daemon tells the other, and the other fetches it. When the
computers connect again, each fetches the main branch of the other. A main
branch that has nothing the other lacks is brought forward to it with `git
merge --ff-only`, as a pull does; the worktrees it made late are asked to
take it in, one at a time, as after a merge on that computer
([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)).
Nothing else moves a main branch by itself.

**Two main branches that parted are told, and joined on request.** When each
one has commits the other lacks, which happens when both merged while they
were apart, the line of the repository says so on both computers, with how
many commits each has. "Join" on either merges the main branch of the other
into its own, with a merge commit; the other then follows by fast-forward. A
conflict is handed to an agent, as the merge of worktrees together does
([ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md)).

**A worktree is made from the main branch of its computer**, after the
fetch above when the other computer answers. A task started on the desktop
from the laptop starts from the main branch of the desktop, which is the
laptop's one when they were together.

**Before this exists**, the main branches meet through the remote, with the
push and the pull of ADR-0035, which exist.

## Consequences

- Each computer works alone: it merges, makes worktrees and keeps its main
  branch whether the other answers or not.
- While the two are connected, a merge on either reaches the other in the time
  of a fetch on the local network: the size of what it adds.
- Nothing goes through a forge and nothing needs the Internet. Branches that
  are being worked on are not published.
- Two main branches that parted need a merge commit, and someone to say so.
  For one user who works on one computer at a time, it happens when both
  merged while apart.
- A merge commit made to join the main branches is not what any agent
  tested. The tests of the repository are to be run on it, as after the merge
  of worktrees together.
- The link serves a second protocol, git's own, beside the client protocol.
  It reads repositories only: `upload-pack`, nothing that writes.
- A main branch that cannot be brought forward because of files that are not
  committed in its main working tree stays where it is, and says why, as a
  pull does today.
- Merging together worktrees that are on two computers is left for later.

## Alternatives considered

- **One computer whose main branch is the reference**, where every merge goes,
  the others following it. What this record first proposed. There is never a
  merge commit to make between main branches. A worktree cannot be merged, nor
  one made from the latest main branch, while that computer is away or off,
  which the owner does not want.
- **Always through the shared remote**: each computer pushes its main branch,
  the other pulls it. It exists today, nothing to write. It needs a remote
  and the Internet, and a repository without a remote has no way at all. It
  is what is used until this exists, and it still works beside it.
- **Pushing into the other computer** (`git push` to its clone). One move
  instead of two. It writes into a repository where agents work, and git
  refuses a push into a branch that is checked out unless told otherwise.
- **A shared file system** (NFS, sshfs) holding one clone for both. One
  repository, nothing to carry. Git is slow on such file systems, its locks
  are not reliable there, and a laptop away from home loses its repository.
- **Joining parted main branches by rebase** rather than by a merge commit.
  A straight history. It rewrites commits that are already on a main branch,
  which other worktrees started from.

## References

- [git-remote-helpers](https://git-scm.com/docs/gitremote-helpers) and
  [git-upload-pack](https://git-scm.com/docs/git-upload-pack).
- [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0052](0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md).
