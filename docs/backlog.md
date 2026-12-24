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

Asked for on 2026-12-25. A new agent is proposed with the latest model of the
kind that suits the task, not with an older one. It holds for every vendor,
Claude first.

Today `MODELS` in `crates/gypaete-agents/src/claude.rs` has the short names of
Claude Code, taken to stand for the latest of each kind. They do not always:
on 2026-12-24, `--model opus` of Claude Code 2.1.347 ran `claude-opus-5-5`,
while `claude-opus-5-6` was there and ran in other sessions. A full name is
accepted by `gypaete propose` and by Claude Code. What is not known is where to
learn the latest ones from: Claude Code has no command that lists them, and a
list written in the code gets old. The choice of a proposal should also show
the version, which "Opus" alone hides.

## Quick fixes

### A window test that depends on time

`a_drag_past_the_top_scrolls_and_selects_until_it_is_released` failed once on
2026-12-24, while other agents were compiling, and passed the 29 times that
followed. It waits 50 ms for a scroll to be over, which was not enough:
`crates/gypaete-desktop/src/window_tests.rs`. It should wait for the event
instead.
