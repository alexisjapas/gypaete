# ADR-0020: Text is selected by each client, on the screen it shows

- Status: Proposed
- Date: 2026-12-23
- Refines: [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)

## Context

Nothing could be copied out of a session, except what its program copies
itself (OSC 52). Supervising agents means copying from them all the time: a
command to run elsewhere, a path, an error message.

Where things are:

- The terminal of a session is in its host
  ([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). A client
  has a copy of the screen, which it asks for frame by frame
  ([ADR-0015](0015-clients-pull-grid-updates.md)), and nothing of the
  history beyond what the screen shows.
- `alacritty_terminal` has a selection of its own, kept in the terminal: it
  follows the text when the screen scrolls and reaches into the history.
- Several clients can show one session, and each is to scroll on its own, as
  the owner required when accepting ADR-0015. What one of them selects is no
  more the business of the others.
- A screen does not say where its lines end. A line too long for the screen
  fills several rows, and nothing in a frame told a row that goes on from one
  that ends.

## Decision

**A selection belongs to the client that makes it.** The host and the daemon
know nothing of it, and no message carries it.

**It is made on the screen the client shows**, by plain data and pure
functions in `gypaete-term` (`Selection`): the shared core every client is
built on ([ADR-0008](0008-android-client-on-shared-rust-core.md)), so that
all of them select by the same rules.

- A selection goes from where a button went down to where the pointer is,
  counted in halves of cells: a cell is selected from its middle.
- It is made of cells, of whole words (a second click) or of whole lines (a
  third). A word is what stands between blanks, quotes, brackets, commas and
  semicolons: a path with its line number is one word, and so is an address.
- A line is a line as the program wrote it. One that the screen cut is
  copied as one line, and a word or a line that is clicked is taken over the
  rows it fills. What is blank at the end of a row was not written, and is
  not copied.
- A wide character that is half selected is selected.

**A frame tells where a line is cut**: one more flag on the last cell of a
row, 64, which says that the line goes on in the next row. It is an addition
to frames ([ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md)).

**A selection is of the text it was made on.** When the screen no longer
shows that text there, nothing is selected any more. A selection does not
follow text that scrolls.

**In the window:**

- The left button selects when the program did not ask for the mouse, and
  whenever Shift is held, which by convention keeps the mouse from a program
  that did.
- Releasing the button makes what is selected the primary selection, on the
  systems that have one. A middle click pastes the primary selection.
- Ctrl+Shift+C copies what is selected to the clipboard. That key is never
  passed on to the program, selection or not: it holds Control-C.
- What is selected is drawn in the two default colors of the terminal, the
  other way round.

## Consequences

- Selecting never waits for the host. It costs the same on a slow link to
  another machine as on this one.
- A selection cannot hold more than the screen shows: it does not reach into
  the history, and dragging past an edge does not scroll. To copy more than a
  screen, the history is scrolled and copied in parts, or the window is made
  larger. Lifting that needs a request for the text of lines that are not on
  the screen, which a client can make without the selection moving to the
  host. Nothing is decided.
- A selection is lost when the program writes over it or scrolls it. While
  the history is scrolled back, output does not move the view, so text can
  be selected there while a program writes. A test of `gypaete-term` holds
  that.
- A host started by an earlier build does not send the flag: until its
  session ends, a line the screen cut is copied as the rows it fills.
- Systems without a primary selection have Ctrl+Shift+C only. The window has
  only been run on Linux so far.
- `gypaete attach` has no selection of its own. What the terminal it runs in
  selects of it was not looked at.
- Not done: a rectangular selection, extending a selection with another
  click, recognizing addresses to open them.

## Alternatives considered

- **Keep the selection in the terminal, at the host**, with the one
  `alacritty_terminal` has. It follows the text and reaches the whole
  history. But the host would keep one selection for each client, every
  movement of the pointer would be a message to the host and a frame back,
  which is felt on a remote link, and a frame would no longer be the screen
  of the session but the screen as one client sees it.
- **Copy to the clipboard as soon as text is selected.** One key less. It
  replaces what the clipboard held at every drag, which the primary
  selection exists to avoid.
- **Another modifier than Shift to select under a program that asked for the
  mouse.** Shift is what `gypaete-term` already keeps for the terminal when
  it encodes the mouse for a program: with Shift, the wheel scrolls the
  history. One key for both is one thing to remember.
- **Draw what is selected as a tint over the cells.** It keeps the colors of
  the text. A tint that shows on a dark background does not show on a light
  one, and a program draws both on one screen.

## References

- [ADR-0008](0008-android-client-on-shared-rust-core.md),
  [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md),
  [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)
