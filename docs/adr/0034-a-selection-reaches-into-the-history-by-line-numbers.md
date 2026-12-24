# ADR-0034: A selection reaches into the history, by numbers the session host gives to lines

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0020](0020-text-is-selected-by-each-client.md),
  [ADR-0021](0021-each-client-has-its-own-place-in-the-history.md)

## Context

[ADR-0020](0020-text-is-selected-by-each-client.md) gave the selection of
text to the client that makes it, on the screen it shows. It said what that
costs: no more than a screen can be selected, dragging past an edge does not
scroll, and a selection is lost as soon as its text scrolls. It also said
that lifting this needs a request for the text of lines that are not on the
screen, and decided nothing.

The owner asked for it on 2026-12-24: to drag past an edge, to scroll and
keep what is selected, to extend it with Shift and a click, and to copy all
of it. With two conditions: the history is not sent to the clients, and what
is copied is never another text than the one that was shown as selected.

Where things are:

- The history is in the session host. A client has the lines it shows. Two
  frames of the same session do not say which lines they have in common, so
  a client cannot follow a text from one to the next.
- `alacritty_terminal` 0.26 does not number lines, and does not say how many
  it pushed into the history. The length of the history says it until the
  history is full, and nothing after that.
- A client, its daemon and the host of a session can be of three builds:
  hosts are not restarted when Gypaete is
  ([ADR-0019](0019-the-daemon-is-replaced-on-request.md)).

## Decision

In short:

- **The selection stays with the client**, as ADR-0020 decided. It is
  attached to lines, no longer to places on the screen.
- **The host numbers the lines** of a terminal, and each frame says which
  lines it shows.
- **A client asks the host for the text of lines** it does not have, only
  for those it needs, when it copies.
- **A selection keeps the text it is of**, and is over as soon as the
  terminal is seen to hold another one there: it is then neither shown nor
  copied, in whole or in part.

**Numbers of lines.** A line keeps its number from the screen to the end of
the history, whoever looks at it. A frame has the number of its first row,
that of the oldest line the terminal holds, and which *numbering* they belong
to. A new numbering starts, and the numbers of the one before name nothing,
when lines can no longer be followed: the size of the terminal changed, the
history was cleared, a program took or left the alternate screen, or more
lines were printed at once than the history holds.

A change of the numbers alone is not a reason to send a frame: a program that
prints the same line over and over still costs its clients nothing.

**Reading lines.** One request, `ReadLines`: a numbering, a first line, how
many. The answer has the text of the lines, which of their cells are halves
of wide characters, and whether each goes on in the next row. It has no
colors. The host answers with 1000 lines at most, fewer for a very wide
terminal, and with none when the numbering is over or when it no longer has
the first line. Only a client that is attached to the session can ask.

**What a selection does when the terminal changes:**

| What happens | The selection |
|---|---|
| The terminal scrolls, by the wheel or by what is printed | Stays on its text, shown or not |
| The program writes elsewhere, on the same row included | Stays |
| The program writes over it, on the screen that is shown | Is over |
| The program writes over it, out of sight | Is over when it is copied or shown: nothing is copied |
| The history forgets its first line | Is over, not cut |
| The history is cleared, or the terminal reset | Is over |
| The size of the terminal changes | Is over |
| A program takes or leaves the alternate screen | Is over |

To hold the fourth line, a copy reads again from the host all that is
selected and not on the screen, and compares what it had seen of it.

**In the window**, on top of what ADR-0020 says:

- A drag past the top or the bottom of the terminal scrolls, faster the
  further away the pointer is: from about 10 lines a second to 1500. What
  drives it exists only while the button is held, the pointer is past an
  edge, and there is something to scroll to.
- Shift and a click extend what is selected to there, from where it started,
  by words or lines if it is made of those. Under a program that has the
  mouse, where Shift is also what starts a selection, a click extends and a
  drag starts a new one.
- The blanks after the text of a row are never copied, also when the pointer
  stopped among them. Until now they were, unless the row was selected to its
  end.
- The primary selection and the clipboard are written once the lines were
  read, which is at once when all of them are on the screen.

**An older host or daemon** sends no numbers. The selection is then the one
of ADR-0020: that of the screen, lost when it scrolls. Nothing is asked of
that host, which would not answer.

## Consequences

- Dragging, scrolling and extending never wait for the host. Copying what
  the screen does not show does: one exchange for 1000 lines. The rest of the
  window goes on meanwhile.
- A client holds the text of what is selected once it was copied, and forgets
  it with the selection.
- Text that was never on the screen between the two ends of a selection is
  read when it is copied, and is what is there at that moment. Only what the
  client showed can be compared.
- Making the window larger loses the selection. Following it through a new
  size would need the emulator to say where each line went.
- The numbers cost the emulator a move of its view around each piece of
  output it takes in, and frames a few bytes. The measurements are in
  [performance.md](../performance.md#a-selection-in-the-history).
- How lines are counted relies on `alacritty_terminal` keeping a view that is
  scrolled back on its lines. Tests of `gypaete-term` hold it, with a full
  history too: an update that changes it shows there.
- The numbers are there for whatever needs to name a line later, such as a
  search. Nothing is decided.
- Not done: a rectangular selection, searching the history, extending from
  the nearest end rather than from where the selection started.

## Alternatives considered

- **Keep the selection in the host**, with the one `alacritty_terminal` has.
  It follows the text and reaches the whole history, for free. ADR-0020 set
  it aside, and the reasons hold: one selection for each client in the
  host, a message for every movement of the pointer, and a frame that would
  be the screen as one client sees it. It also follows the *place* of a text
  the program writes over, and copies what is there now.
- **Send the history to the client**, whole or as it is scrolled through. The
  client could then select in it alone. It is what the owner ruled out, and
  it would be sent again after each change of size.
- **Name lines by how far they are from the bottom.** No numbering is needed.
  But what a client asks for is no longer what it meant once the program
  printed a line in between, and nothing tells.
- **Send a digest of each line instead of comparing texts.** Smaller than the
  text, for lines a copy needs whole in any case.
- **Drop a selection that goes out of sight if anything was written since.**
  No need to read again, but it would lose nearly every selection made while
  an agent works, which is when text is copied.

## References

- [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)
