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

## Quick features

### The latest Codex model of each kind in a proposal

Asked for on 2026-12-25, for every vendor, Claude first. The agent that
proposes another one chooses only the kind of model, and the version is always
the latest of that kind. For Claude Code this is done: Gypaete gives it the name
of the kind (`MODELS` in `crates/gypaete-agents/src/claude.rs`), Claude Code
knows which version it stands for, and the tab that is shown says which one
runs, for an old one to be seen. For Codex, the list it gives has versions in
its names (`gpt-6-luna`, `gpt-5.6-luna`): how to tell the latest of each kind
was not looked at.
