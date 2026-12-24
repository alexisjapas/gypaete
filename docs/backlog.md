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

## Quick features

### Other bones for each worktree that falls

Asked for on 2026-12-24. When a second worktree falls while the bones of the
first are still there, it breaks into other bones, and what is left of it is
added to what is there already. No two that fall leave the same ones.

Today every line after the first leaves a single bone, whose place in a folded
list is always the same: `bones_of` in `crates/gypaete-desktop/src/feast.rs`.
The bird has to come for all of them, and the owner approves drawings before
anything changes in the window.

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

## Quick fixes

### A window test that depends on time

`a_drag_past_the_top_scrolls_and_selects_until_it_is_released` failed once on
2026-12-24, while other agents were compiling, and passed the 29 times that
followed. It waits 50 ms for a scroll to be over, which was not enough:
`crates/gypaete-desktop/src/window_tests.rs`. It should wait for the event
instead.
