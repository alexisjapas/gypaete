# ADR-0028: The agent of a worktree says it is ready to merge, the user merges

- Status: Proposed
- Date: 2026-12-23
- Refines: [ADR-0010](0010-worktree-model.md),
  [ADR-0018](0018-git-is-the-record-of-worktrees.md)
- Refined by: [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  for how agents are told, what is said once it is merged, and the merge

## Context

[ADR-0010](0010-worktree-model.md) gives each task a worktree, a branch and an
agent, and says nothing of how the work comes back. Until now the user had to
notice that an agent was done, find out whether its branch could be merged,
and merge it in a terminal, or ask an agent to.

*Done*, the status of an agent, does not answer it. It says that a turn has
ended: the agent may have asked something, stopped half way, or not committed.

Two things make several worktrees harder than one. Each merge moves the
branch the others go to, so that what was tested is no longer what would be
merged. And whoever resolves a conflict has to know what the change was for,
which is what the agent that wrote it knows, and one in the main working tree
does not.

What was observed on 2026-12-23 with Codex 0.177.4, with `codex sandbox` and
`sandbox_mode="workspace-write"`: a command could not connect to the socket of
the daemon, unless `sandbox_workspace_write.network_access` was set, and `git
commit` could not write in a worktree, whose git directory is in the main
working tree.

## Decision

**The agent of the worktree prepares its branch.** It takes in what the main
working tree has checked out, resolves the conflicts, runs the tests and
commits. It is told so when its conversation starts
([ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)), and what the
repository says in its `AGENTS.md` comes first.

**It then says so, with `gypaete ready "<what was done>"`**, typed in the
worktree. The user can say it too, from the menu of the worktree in the
window, and either can take it back. That an agent ended its turn never says
it.

**Gypaete checks what git can tell, and refuses otherwise.** The worktree is
not the main working tree, is on a branch, holds nothing that is not
committed, has at least one commit the main working tree does not have, and
has every commit the main working tree has checked out. The refusal says what
to do, because an agent reads it. Whether the tests pass is not checked:
Gypaete does not know how they are run.

**Being ready is about one commit.** The daemon keeps, for the path of the
worktree, the commit that was declared and the summary, in `ready.json` in
its data directory. All the rest is asked of git each time worktrees are
listed:

- another commit is checked out, or something is not committed: the worktree
  is not ready, and nothing is said of it;
- the main working tree has everything: it is *merged*;
- the main working tree has commits it does not have: it is listed as
  *behind*, by how many;
- otherwise it is *ready*, with its number of commits and its summary.

**The user merges.** Nothing touches the branch of the main working tree
without the user having asked for that merge. The first of these exists, the
others are **planned**, in this order:

1. A merge from the line of a worktree that is ready, in the main working
   tree and on this machine, with its removal
   ([ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)).
2. Those that are ready as a queue, merged one at a time. After each merge
   the agent of the next one is asked to take in the new state of the branch
   and to run the tests again.
3. A pull request instead of a local merge, as a setting of the repository,
   with milestone 6 and through the forge trait of
   [ADR-0009](0009-git-and-github-through-clis-behind-traits.md).

**Local is the default.** It needs neither a remote nor an account, and a pull
request brings little to someone who works alone and whose tests ran in the
worktree.

## Consequences

- What is shown as ready was checked against git when it was listed. A
  commit, a change or a merge made since makes it stop, without anyone taking
  the declaration back.
- "Ready" rests on the word of the agent for the tests and for the work being
  complete. The user still reviews.
- `ready.json` is the first thing kept about a worktree that git does not
  hold. It is not a second list of worktrees: an entry for one that is gone,
  or for another commit, says nothing.
- For each worktree that was declared, a listing runs `git status` once and
  `git rev-list` twice. The others cost nothing more. `git status` is run
  without its optional locks, so as not to be in the way of the agent.
- Nothing watches the repositories (ADR-0018). The daemon announces that
  worktrees may have changed each time the agent of a session in a
  repository ends its turn, so that the clients ask again. What is done in a
  terminal, or outside of Gypaete, is only seen at the next listing.
- A branch that was merged by squashing or rebasing is listed as behind, not
  as merged: its commits are not those of the main working tree.
- A repository that is moved loses the declarations of the worktrees that
  moved with it. They have to be made again.
- In the default sandbox of Codex, neither the commit nor `gypaete ready`
  works: the user has to allow them outside of it.
- An agent that Gypaete does not tell, any but Claude Code and Codex, never
  says it is ready unless its repository asks for it. The user can do it by
  hand.

## Alternatives considered

- **An agent in the main working tree that merges.** It does not know why the
  changes were made, holds the main working tree while it resolves conflicts,
  and would change the branch everything starts from without a question.
- **Taking *done* for ready.** Nothing to type. It is wrong each time an
  agent ends its turn on a question or before it committed.
- **Merging as soon as a worktree is ready.** The fewest gestures. Nobody
  would have looked at the work, and the next worktrees would be behind
  without the user knowing why.
- **A mark in git**, as a note, a ref or a trailer of the commit. It would go
  with the repository, and be pushed with it, for something that only matters
  on this machine and until the merge.
- **Keeping the state itself**, ready or not, instead of a commit. It would
  have to be corrected at each change, by something that sees all of them.
- **Running the tests in Gypaete before it accepts.** It would check the one
  thing that is taken on trust. It needs a command declared by each
  repository, and a place to show how it went. It can be added later without
  changing the rest.
- **Pull requests only.** They keep a trace and run CI. They need a remote,
  an account and a forge, for a tool whose base is local.

## References

- `crates/gypaete-daemon/src/ready.rs`, for what is kept.
- `git status`, under "Background refresh", for optional locks:
  <https://git-scm.com/docs/git-status>.
