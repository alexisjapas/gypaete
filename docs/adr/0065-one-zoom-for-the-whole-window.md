# ADR-0065: One zoom for the whole window

- Status: Accepted
- Date: 2026-12-26

## Context

Ctrl+plus, Ctrl+minus, Ctrl+0 and Ctrl+wheel zoomed the terminals and what is
read beside them: the changes, the sheets and the questions. The list, the
tabs, the buttons and the dialogs kept their size. On 2026-12-25 the owner
asked for all of it to be zoomed. Whether there is one zoom for everything, or
one for the window and another for the content on top, was left open; on
2026-12-26 the owner chose one zoom for the whole window.

GPUI 0.3 has no zoom. Its `Window::set_scale_factor` is only compiled for
tests. The rem size of a window changes only what is given in rems, and nearly
all the sizes of ours are in pixels: about 750 `px(...)` and 75 constants, in
some 50 files.

## Decision

**There is one zoom, for the whole window**, as in a browser. The keys, the
steps, from 50% to 300%, and the setting that keeps it are those of before.

**A size is written as it is at 100%, with a `px` of ours**, in `zoom.rs`,
which multiplies it by the zoom; a constant is a `Px`, which does so when it
is used. `gpui::px`, written in full, is for what is measured on the screen
already and for the desktop. A test fails if a file takes `px` from GPUI.

**Lines of one pixel stay so**, as the borders GPUI draws do.

**The list has its width without zoom**, and is as wide as the zoom makes it.
Where the window has less than 360 pixels once the zoom is taken off, the list
is folded, whatever was asked, and comes back as it was when there is room.

## Consequences

- Who zoomed only to read a terminal has less room for it: the list and the
  tabs grow too. Folding the list gives most of it back.
- A window that is zoomed lays itself out as a smaller one does: the names of
  the tabs go away, and what is beside the terminals takes their place.
- The eye does not unfold the list while there is no room for it.
- New code gets the zoom by writing sizes as before. What is counted from
  sizes on the screen must not be given to our `px`, or it is zoomed twice.
- The zoom is kept for the thread of the windows, and not passed to each
  function that has a size. It is set when a window is drawn, and all windows
  share it.
- The marble is not zoomed: it is a ground, and has no size of its own.

## Alternatives considered

- **A second zoom for the content, on top.** It would keep what was there: a
  terminal with large letters beside a small list. It needs other keys, a
  second setting, and a way to tell which of the two is not at 100%. It can be
  added later: the content would multiply its sizes once more.
- **Sizes in rems**, as the content had. GPUI would do the multiplication, but
  not where a size is counted with or painted, which needs pixels, and every
  size would be written in another way.
- **A platform of ours around the one of GPUI**, that tells it of a larger
  scale and a smaller window. No size would have to change, and lines would be
  zoomed too. It means passing on some 150 functions of an interface that
  changes with GPUI, where one that is forgotten fails without a word, and the
  window tests, which make their own platform, would not go through it.

## References

- [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md), the list and the tabs
