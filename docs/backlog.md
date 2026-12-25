# Backlog

Small things that are wanted and put off: what each should do is known, for
the most part, and nobody has started it. They wait for the owner to say when.

| Where | What is there |
|---|---|
| [Roadmap](roadmap.md) | The milestones, and what is large |
| This page | What is small, thought through, and for later |
| [Ideas](ideas.md) | What is not thought through, and not planned |

An entry says what is wanted, since when, and what is known of the code. It is
taken out by the change that does it.

## Fewer conflicts between branches

### Files that many branches change at once

Agreed with the owner on 2026-12-25, to have fewer conflicts between branches.
Of the 37 times a branch took `main` in, on 2026-12-24 and in the first minutes
of the next day, 24 were in conflict. After `docs/adr/README.md`, the files that
conflicted most were `gypaete.proto` and `workspace.rs` (8 times each), then
`look.rs` and `registry.rs` (6 each).

Each is to be split by subject, with no change of behavior, so that two features
do not meet in one file. It is to be done when few branches are open: it puts in
conflict all those that change these files.

### What a merge would make the agents at work do

Agreed with the owner on 2026-12-25. On a worktree that is ready, a word says
whether its merge is in anyone's way: nobody's, or the names of the worktrees at
work that will have to adapt. It is told and prevents nothing.

It comes from trying the merge with `git merge-tree`, as is done between the
worktrees that are ready
([ADR-0044](adr/0044-worktrees-are-merged-together-once-tested-together.md)),
and not from the files they have in common. On that day two open branches had 11
files in common and no conflict, and two others had 13 and conflicts in 4. Only
what the worktrees at work have committed can be tried, so it has to say that it
is what is known so far.

To merge early is the better way most of the time: the agent at work has to take
`main` in anyway, and knows its subject. It is worth waiting when another
worktree is almost ready, for one check of both, or when the one that is ready
moves a lot of code. Two worktrees that merge without a conflict can still break
one another, which only the tests tell.

To start after `merging-subtree` is merged: it changes the same lines of the
list. What tells before an agent is started that its subject meets the work of
another is for [an agent that organizes the others](ideas.md#an-agent-that-organizes-the-others).

## Quick features

### The latest model of each kind in a proposal

Asked for on 2026-12-25, for every vendor, Claude first. The agent that
proposes another one chooses only the kind, among Haiku, Sonnet, Opus and
Fable: the smallest that is well able to do the task. The version is not its
choice: it is always the latest of that kind.

Gypaete already gives Claude Code the name of the kind (`MODELS` in
`crates/gypaete-agents/src/claude.rs`), and it is Claude Code that knows which
version it stands for. What that is depends on the version of Claude Code: with
2.1.347, `opus` ran Opus 5.5, and its documentation says that `opus` and
`sonnet` are the 5.6 ones from 2.1.354 on
(<https://code.claude.com/docs/en/model-config>, read on 2026-12-25).

So the way to start from is to keep these names, with no list of versions in
Gypaete, which would get old, and to keep Claude Code up to date. What is left
to do is to show in the window which version an agent really runs, for an old
one to be seen. For Codex, the list has versions in its names: how to tell the
latest of each kind was not looked at.
