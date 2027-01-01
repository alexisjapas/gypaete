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

### Zoom of the whole window

Wanted since 2026-12-25, to be started once the review in words and the
connections from the window are merged: it touches nearly every file of the
desktop crate. Ctrl+plus, Ctrl+minus, Ctrl+0 and Ctrl+wheel already zoom the
terminals and what is read beside them (`zoom.rs`, through the rem size of the
window); the list, the tabs, the buttons and the dialogs keep their size.

GPUI has no zoom of a whole window: `set_scale_factor` exists only for its
tests. About 750 `px(...)` and 75 constants in pixels, in some 50 files, would
go through a helper of ours that follows the zoom, as `zoom::read` does for the
content. Whether the window has one zoom for both, or the content its own on
top, is to be decided then.

### The text of the chosen topic is parsed once

Since 2026-12-31. The page of a project parses the text of the topic that is
looked at again at each frame: 20 ms in a debug build for a text of 63 KB.
Keep the blocks beside the picture (`Topics::drawn`).

## Small faults

### The pages of projects

Found by the reviews of 2026-12-31, none of them serious:

- A README written from right to left is shown as a single letter.
- A commit dated in the future says "Today".
- The topics of a computer that leaves while they are read stay hidden.
- Reading what a project looks like (`read_overview`) has no time limit, nor has
  the part of git in reading what is to be decided (`read_decisions`): a git
  that hangs keeps one of the two readings a computer is asked for together.
- In a window 420 wide with the list open, a date goes past the edge.
- The number of topic files that were left out can be too high, and in a very
  large folder a topic tied by its `Branch:` line only is not read first.

### Two tabs opened at once

Seen in a test on 2026-12-31: on a busy computer, a second tab opened right
after the first can make the window lose the first one.

### Tests that fail now and then under load

- `merge_waits_for_a_reviewer_at_work_and_comes_back_whatever_ends_it` has to
  wait for `ReviewStep::Void(_)`.
- `a_new_worktree_is_set_up_before_its_program_starts`, seen once.
- `a_line_with_another_secret_is_refused_and_ends_the_pairing`, seen once,
  cause unknown.
- `a_pairing_ends_when_its_time_has_passed`, seen once.
