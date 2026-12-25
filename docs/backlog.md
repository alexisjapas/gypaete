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

### The latest Codex model of each kind in a proposal

Asked for on 2026-12-25, for every vendor, Claude first. The agent that
proposes another one chooses only the kind of model, and the version is always
the latest of that kind. For Claude Code this is done: Gypaete gives it the name
of the kind (`MODELS` in `crates/gypaete-agents/src/claude.rs`), Claude Code
knows which version it stands for, and the tab that is shown says which one
runs, for an old one to be seen. For Codex, the list it gives has versions in
its names (`gpt-6-luna`, `gpt-5.6-luna`): how to tell the latest of each kind
was not looked at.

## Quick fixes

### A window test that depends on time

`a_drag_past_the_top_scrolls_and_selects_until_it_is_released` failed once on
2026-12-24, while other agents were compiling, and passed the 29 times that
followed. It waits 50 ms for a scroll to be over, which was not enough:
`crates/gypaete-desktop/src/window_tests.rs`. It should wait for the event
instead.
