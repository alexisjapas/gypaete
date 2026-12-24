# ADR-0036: The changes are shown beside the terminal, or with all the room

- Status: Proposed
- Date: 2026-12-24
- Refines: [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md),
  whose choice to show the changes only in the place of the terminals it
  replaces

**In short.** The changes of a place open to the right of its terminals, which
keep the keys. The user drags the edge between them, or gives the changes all
the room and takes it back. A window that is too narrow for both shows the
changes alone.

## Context

[ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md) put the
changes in the place of the terminals, and set a side panel aside: there was
no room for both at the usual size of the window. The owner used it and asked
on the same day for the opposite default, to keep talking to the agent while
reading what it did, with a way to give the changes everything.

## Decision

**They open on the right**, with half of the room, and the terminal keeps the
keys. A click gives the keys to what it is on. The edge is dragged, two clicks
on it give half again, and the window keeps the share for the next one.

**All the room on request**, with a button of the changes or Ctrl+Shift+F, and
back the same way. They are beside again the next time they are opened.

**Alone where both do not fit**: when the terminals would have less than 360
pixels or the changes less than 340.

**Choosing a tab does not close them.** With all the room, it brings them
back beside the terminal of that tab.

**The rules on what was read do not change.** Changes that are beside the
terminal were opened, and the message of an agent whose terminal is next to
them is on the screen. "Review" can so lead to "Merge" in one step, when that
terminal is the one that is shown.

## Consequences

- A terminal gets another size each time the changes open or close, and the
  program in it draws again.
- Escape and the letters only work in the changes once they were clicked, or
  have all the room.
- The first words of the agent are only repeated above the changes when its
  terminal is not on the screen.

## Alternatives considered

- **Keep the tab in the place of the terminals, and add a panel.** Two ways
  to show the same thing, and two states to keep.
- **Give the keys to the changes when they open**, as when they have all the
  room. What is typed for the agent would be taken for their keys.
- **One of the parts terminals are split into.** It could go on any side. The
  layout belongs to the tabs of sessions, which end, and the changes do not.
