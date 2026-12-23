# ADR-0015: Clients pull grid updates, one frame at a time

- Status: Accepted
- Date: 2026-12-22, accepted on 2026-12-23 on one condition about the scroll
  position, stated under Decision

## Context

A client attached to a session has to show its terminal. Two things can cross
the process boundary:

- the program's **raw output**, which the client feeds to its own terminal
  emulator;
- the **grid**: the cells, the cursor and the input modes, computed once by
  the emulator that sits next to the pseudo-terminal.

The requirements that weigh on the choice:

- Attaching, and reattaching after a lost connection, must show the exact
  screen (exit criterion of milestone 1).
- A phone on a mobile network is a first-class client. It must stay usable
  when an agent prints faster than the link can carry.
- The UI holds what it displays and no more
  ([architecture](../architecture.md#performance-principles)).
- Nothing wakes up on a timer to see whether something changed.

A fact found while preparing this decision: `alacritty_terminal` 0.26 cannot
export its full state. The screen that is not displayed (the primary one while
a full-screen program runs), the scrolling region, the tab stops and the
keyboard mode stack are private fields without accessors. A client that
attaches in the middle of a raw stream needs exactly that state to continue
correctly.

## Decision

Clients receive the grid, not the raw output. They run no terminal emulator.

A client **asks** for each frame. The answer comes as soon as the screen
differs from the last frame that client received, and contains the rows that
changed, plus the cursor, the size and the input modes. The first answer after
attaching contains every row. A client asks for the next frame once it has
drawn the previous one, so at most one frame is in flight per client.

Input is encoded by the client, with the modes carried by the last frame it
received, and sent as bytes. This is what a terminal at the end of an SSH
connection does.

For now, the scroll position in the history is shared: everyone attached to a
session sees the same lines, as with tmux's copy mode. That is a limitation of
milestone 1, not part of this decision. The owner accepted this record on the
condition that each client can later have a position of its own, and that
nothing chosen here stands in the way. No client may rely on the position
being shared. What keeps the way open is listed under Consequences.

## Consequences

- The screen shown after attaching is the emulator's, cell for cell. Nothing
  is reconstructed.
- No queue can grow. A slow client receives fewer frames, each one describing
  the state at the time it is sent; the output printed in between is never
  transmitted. This is the idea behind Mosh's state synchronization.
- An idle session sends nothing, and so does a session nobody draws: a hidden
  window stops asking. No timer is involved.
- The work per frame is bounded by the size of the screen, not by the volume
  of output.
- Scrolling through history is a round trip per step. It is imperceptible on
  a local socket and will not be on a slow link; fetching history by pages is
  left for when the phone client needs it.
- Until each client has its own scroll position, two clients attached to one
  session cannot look at different parts of its history, and one that scrolls
  moves the other. Nothing in the protocol depends on that:
  - a frame already describes the view of one client, with its own offset
    into the history;
  - a scroll request already comes from one client, and the message that
    carries it from the daemon to the host has a field that names that
    client, unused for scrolling today;
  - `alacritty_terminal` lets the host read any line of the history, whatever
    position the emulator displays itself.

  The change is therefore confined to the host and needs no new protocol
  version. A session whose host was started before the change keeps the
  shared position until it ends.
- Attaching from a plain terminal cannot pass bytes through: the CLI has to
  redraw frames with escape sequences, as a terminal multiplexer does, and the
  outer terminal's own scrollback does not hold the session's history.
- Selecting, copying and searching text beyond the visible rows will need
  requests of their own, served where the emulator is.
- A client encodes input with modes that may be a frame old. A program that
  switches modes and receives a key within the same instant can get that key
  in the old encoding.
- Frames are not compressed. Rows are sent as packed cells, with the
  repetition at the end of a row elided. What that costs on a mobile link is
  to be measured in milestone 4.

## Alternatives considered

- **Raw output, with an emulator in every client.** Scrollback, selection and
  search stay local and need no protocol; attaching from a terminal is a
  pass-through. Rejected for four reasons. The state a client needs when it
  attaches would have to be rebuilt from a description of the emulator's
  state, which the emulator cannot export completely (see Context). Every
  attached client would hold a second copy of the scrollback: the prototype
  grew by about 30 MiB when its 10,000 lines of 112 columns filled up
  ([performance.md](../performance.md)). A flood of output would have to be sent in full, or
  dropped and followed by a resynchronization. And two emulators of different
  versions can disagree about the same bytes.
- **Grid updates pushed on every change.** No request per frame. Under heavy
  output the sender needs either a rate limit, which is a timer, or a queue
  per client, which can grow. Pulling gives the same latency when a request is
  already waiting, which is the steady state.
- **A scroll position per client, in milestone 1.** This is where the design
  has to go (see Decision); it was left out of the milestone because of one
  difficulty. A view that is scrolled back must stay on the same lines while
  output pushes them up. Once its history is full, `alacritty_terminal` does
  not report by how many lines the content moved; it only corrects the one
  position it manages itself. The host will have to keep that count for each
  client. Planned, not scheduled: see the [roadmap](../roadmap.md).

## References

- Keith Winstein and Hari Balakrishnan,
  [Mosh: An Interactive Remote Shell for Mobile Clients](https://mosh.org/mosh-paper.pdf),
  USENIX ATC 2012.
- [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md) for the
  encoding, [ADR-0016](0016-the-session-host-owns-the-terminal-state.md) for
  where the emulator runs.
- What the condition on the scroll position rests on: message `ToHost` and
  its `subscription` field in `crates/gypaete-proto/proto/gypaete.proto`;
  `alacritty_terminal` 0.26.0, `src/grid/mod.rs`, where `Grid` can be indexed
  by any `Line` down to `topmost_line()`, and where `scroll_up` corrects
  `display_offset` and nothing else.
