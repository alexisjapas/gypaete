# ADR-0029: The window merges a worktree that is ready, once its agent was read

- Status: Proposed
- Date: 2026-12-23
- Refines: [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md) and
  [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)

## Context

[ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md) has the
agent of a worktree say that its work is ready, and leaves the merge to the
user, from the menu of the worktree, as the next thing to build. It counts on
the `AGENTS.md` of each repository to tell agents of `gypaete ready`.

The owner asked for three things on 2026-12-23. A worktree that is finished is
seen to be, and goes with one answer and no box to tick. What the agent said
last is read before that is offered. The agent does not merge into the main
branch itself.

What was observed the same day:

- `gypaete` was not on the `PATH` of a session: an agent that is told to type
  `gypaete ready` does not find it.
- Claude Code 2.1.347 gives its model the `additionalContext` that a
  `SessionStart` hook prints. The program of Codex 0.177.4 holds the same
  names for the answer of that hook; it was not run.
- An agent that is asked to close its worktree removes it with git, from
  inside. Its tabs stayed in the window, in a directory that was gone.

## Decision

**The window offers the end of a worktree in two steps**, once no agent there
works or waits:

1. "Review" opens the changes of the worktree, since
   [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md). It
   then leads to the tab of the agent that said it is ready, and to any
   other there whose agent ended its turn while nobody looked. What an agent
   said is read when its terminal is on the screen of the active window.
2. "Merge" then takes its place. It asks one question, which says how many
   commits go where and what is removed, and which Enter answers.

**One answer merges and removes.** `MergeWorktree` names the commit the user
agreed to. The daemon checks again that the worktree is ready at that commit,
that no agent is at work there, and that nothing else prevents the removal.
It merges, then closes the sessions and removes the worktree. Nothing is
pushed.

**The branch goes too, unless the user unticks it.** The question has a box
for it, which is ticked: Enter is still enough. It is deleted last, by `git
branch --delete`, which refuses a branch that is not merged. The owner asked
for both on 2026-12-23, after the first merge they did this way: branches that
are merged pile up.

**The merge only brings the branch of the main working tree forward**
(`git merge --ff-only`). A worktree that is ready has all that the main
working tree has: the merge has no conflict, and gives the state that the
tests of the agent ran on. When git refuses, as for a file that is not
committed and is in the way, nothing changed and nothing is removed.

**A worktree that was merged otherwise says so**, and has a bin in the place
of "Merge". So does one that was removed with git and still has tabs: the bin
closes them. The window finds it out when the worktrees are listed again.

**Gypaete tells agents of the command itself**, by the answer of the
`SessionStart` hook, only in a worktree, with the full path of the program. It
asks them to take in the main branch, to run the tests, to commit, to say what
they did, and neither to merge nor to remove the worktree. It says that what
the user and the repository ask for comes first.

## Consequences

- Nothing reaches the main branch without the user having had the words of the
  agent on their screen. Gypaete cannot know that they were read.
- The history is that of the branches: no commit says that a worktree was
  merged.
- Merging one worktree makes the others that were ready late: their agents
  have to take it in. The queue that ADR-0028 plans is for that.
- "Review" is the word developers have for what comes before a merge. As this
  was first built it led to the words of the agent only: there was no view of
  its changes.
- A button removes something, where ADR-0024 puts that in menus only. It is
  there only when nothing is lost, and it asks.
- The hook of an agent is no longer always silent. Its model reads some two
  hundred words more at the start of each conversation in a worktree, which
  the user does not see. An agent can ignore them.
- A session in the main working tree has its files changed under it by a
  merge, as by any other.
- A terminal in the worktree does not keep the button away: nothing tells a
  shell that waits from a server that runs. The question says that what runs
  there is ended.
- A merge that succeeds can be followed by a removal that fails. The message
  says that it is merged, and the worktree then has its bin.
- What was read is known by the window alone, and kept for the next one with
  the time the agent ended: words that came later are to be read.

## Alternatives considered

- **A merge commit.** It would keep the trace of the task. It needs a message
  and an identity, runs the hooks of the repository, and is another commit
  than the one that was tested. It can become a setting.
- **Merging and removing as two answers.** The worktree could be kept. The
  owner wants one.
- **Keeping the branch**, as was first built. Nothing is lost by deleting it:
  the branch of the main working tree has all its commits.
- **Offering the merge without "Review".** One click less. The user would merge
  without what the agent had to tell them.
- **Only the `AGENTS.md` of each repository**, as ADR-0028 had it. The user
  sees and controls what is said. It has to be written in each repository, and
  the command is not found.
- **`--append-system-prompt`** for Claude Code. The user may give that option
  too, and Codex has none of that name.
- **Closing the tabs of a worktree that is gone without asking.** The last
  words of the agent would go before they are read.

## References

- [Hooks of Claude Code](https://code.claude.com/docs/en/hooks)
- [`git merge`, on `--ff-only`](https://git-scm.com/docs/git-merge)
