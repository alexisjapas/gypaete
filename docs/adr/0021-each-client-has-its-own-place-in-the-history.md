# ADR-0021: Each client has its own place in the history, kept by the session host

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)

## Context

The clients attached to a session shared one scroll position: one that
scrolled moved the others, and one that typed brought them all back to the
bottom. The owner accepted
[ADR-0015](0015-clients-pull-grid-updates.md) on the condition that each
client can have a position of its own. A phone that reads what an agent did
an hour ago must not be moved by the desktop that types in the same session.

Where things are:

- The terminal of a session is in its host, with its whole history
  ([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). A client
  holds a copy of the screen it shows and asks for it frame by frame.
- A frame already describes the view of one client, with its own offset
  into the history, and the host already keeps a subscription for each
  client of the daemon. The message from the daemon to the host has a field
  that names the subscription, which scrolling and typing did not use.
- `alacritty_terminal` has one view of the history. It reads the screen
  from that view, and when the program adds lines it moves the view back by
  as many, so that a view that is scrolled back stays on the same lines.
  It does that for its one view and reports nothing: the length of the
  history tells how many lines were added, but only until the history is
  full. ADR-0015 named this as the difficulty.

## Decision

**The session host keeps, for each subscription, how many lines back into
the history its client looks.** A subscription starts at the bottom.

- **A scroll request moves the view of the client it comes from.** The
  daemon names the subscription of that client in the message it passes on.
  A client that is not attached to the session has no view and scrolls
  nothing.
- **What a client types brings its own view back to the bottom, and no
  other.** A report the program asked for, such as a mouse event, brings
  none back, as before. Neither does what a client types into a session it
  is not attached to.
- **The screen is read once for each place that a client waiting for a
  frame looks at.** The host moves the one view of the emulator to that
  place and reads the screen there, with the code that read it before. The
  clients at the same place share one reading: when nobody is scrolled
  back, which is the usual case, the screen is read once, as before. The
  readings of one round are made without letting the program's output in
  between them.
- **A view that is scrolled back stays on the lines it shows.** Between two
  rounds, the host leaves the view of the emulator where the nearest of the
  scrolled clients looks, and remembers where that is. The emulator moves
  it back as the program adds lines. At the next round, how far it moved is
  how many lines were added, and the other scrolled views move by as much.
  No view goes further than the start of the history: once the lines it
  showed are forgotten, it shows the oldest that are left.
- **When the screen is resized, the views move as the view of the emulator
  does.** That is where the emulator's own rules put the nearest scrolled
  view. With fewer rows, every view keeps the line it starts on. When rows
  are added or lines are cut again for another width, the other views are
  near where they were, not exactly there.
- **A screen that has no history is shown as it is.** While a program has
  the whole screen, as an editor does, every view shows it, and the views
  are at the bottom when the program gives the screen back.
- **A view lasts as long as its subscription.** A client that detaches and
  attaches again starts at the bottom. So does every client after the
  daemon was replaced, since the subscriptions belong to the daemon that
  made them.
- **The protocol does not change version.** The field was there. A request
  that names no subscription is about every view: this is what a daemon
  built before this decision sends, and its clients go on moving together.
  A host started before this decision ignores the field, and its session
  keeps one shared position until it ends.

## Consequences

- Two clients attached to one session look at different parts of its
  history, and neither moves the other. The condition of ADR-0015 is met.
- The history is still held once, in the host. What a client costs there is
  one number, and one more reading of the screen per round when it looks
  where no other waiting client does. Output waits while the screen is
  read, as it did, now for as many readings as there are places. What this
  costs with several clients scrolled apart was not measured.
- The desktop application stays attached to the sessions it has shown, each
  through a view of its own: its place in a session is kept while the
  window shows another one. It is lost when the daemon is replaced.
- The emulator's view is where the host left it, not where a user put it:
  nothing but the host may move it. `gypaete-term` no longer returns the
  view to the bottom when input is sent; whoever shows the view decides.
- A view counts lines from the bottom. Scrolling is still a round trip per
  step, and `gypaete attach` still cannot scroll: both are as ADR-0015
  left them.
- A selection of text is made by each client on the screen it shows
  ([ADR-0020](0020-text-is-selected-by-each-client.md)), which is now its
  own view of the history as well.

## Alternatives considered

- **Reading the lines of the history without moving the emulator's view.**
  ADR-0015 pointed at this: the grid can be indexed by any line. It needs a
  second way of reading a screen, next to the one that reads what the
  emulator displays, and the two would have to agree on colors, wide
  characters, the cursor and what is hidden. Moving the view costs an
  assignment and keeps one way. The count of added lines would be needed
  either way.
- **Counting added lines from the length of the history.** It stops
  growing once the history is full, which is when a long session needs the
  count. The view the emulator corrects keeps moving until it reaches the
  start of the history.
- **Leaving the emulator's view on the client that looks the farthest
  back.** It reaches the start of the history first, and stops telling how
  many lines are added while nearer views still have room to move. The
  nearest one is the last to get there, and by then the others are there
  too.
- **An emulator for each client, or the history copied to each client.**
  Rejected in ADR-0015: a second copy of the history per client, and state
  that cannot be rebuilt exactly.
- **Typing brings every view back.** Simpler: no need to know who types.
  But typing is what the client at the keyboard does all the time, and the
  client that reads the history is another one.
- **Keeping the place of a client that comes back.** A client that attaches
  again, or whose daemon was replaced, would find its place. The host would
  have to know clients across subscriptions and daemons, which nothing
  identifies today. Left out until it is missed.

## References

- `alacritty_terminal` 0.26.0: `Grid::scroll_up` in `src/grid/mod.rs`, which
  moves `display_offset` back when lines are added and bounds it by the
  size of the history; `Term::scroll_display` in `src/term/mod.rs`;
  `src/grid/resize.rs` for what a resize does to it.
- `crates/gypaete-host/src/lib.rs`, functions `follow` and `leave`;
  `crates/gypaete-host/tests/host.rs` and
  `crates/gypaete-daemon/tests/daemon.rs` for the behavior with two
  clients.
- Message `ToHost` and its `subscription` field in
  `crates/gypaete-proto/proto/gypaete.proto`.
