# ADR-0026: Each client says the colors its terminals are drawn with

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)

## Context

On 2026-12-23 the owner asked for a light theme, which the window opens
with, and a dark one. The terminal fills most of the window: a light window
around a dark terminal is not a light theme.

The facts that bound how:

- A program names most of its colors: "red", "the background", one of the
  sixteen of the terminal. What they look like is up to the terminal.
- The session host turns those names into colors when it reads the screen,
  and a frame holds colors only. A client cannot tell a red the program
  named from one it gave as three numbers, so it cannot change one and
  leave the other.
- Several clients can show one session, each with its own look. Each already
  has its own place in the history, for which the host may read the screen
  more than once
  ([ADR-0021](0021-each-client-has-its-own-place-in-the-history.md)).
- A program can ask its terminal for its colors (OSC 10, 11 and 4), to
  choose its own. The answer is one, whoever looks.
- Hosts outlive the daemon and the window. One that was started by an older
  build does not know a new request, and ignores it.

## Decision

**A client says which colors it draws with, and the session host gives each
client frames in its own colors.**

- **The message is a palette:** the sixteen named colors, the text, the
  background and the cursor. The client library sends it for every session
  the client attaches to, before the first frame, and again when it
  changes. The host keeps one for each subscription, next to its place in
  the history.
- **The screen is read once for each pair of a place and a palette** that a
  client waiting for a frame looks with: once, when the clients agree or
  there is one.
- **A new palette is a new screen.** The client gets the rows that look
  different, though the program wrote nothing.
- **A session that is created or started is given the palette of whoever
  asked for it.** Its program, which may ask for the colors at once, then
  gets those it is going to be seen in.
- **A program that asks is told the last palette that was given.** It is
  the same rule as for the size of the screen.
- **A client that says nothing gets the colors of the host,** as before.
  `gypaete attach` says nothing.

The window has two themes, light unless the user chooses otherwise. The one
it was left in is a file of the data directory, `theme`.

## Consequences

- The window and what runs in it change together, without starting anything
  again.
- **A program that asked for the colors before they changed is told again
  if it wants to be**, by turning mode 2031 on: Claude Code does, and picks
  its own colors anew. One that does not, and chose its own for a dark
  background, keeps them on a light one until it is started again or asks
  again. (The first version of this decision left the notification out: a
  Claude Code that was started in the dark theme then showed what its user
  wrote on a dark ground in the light one.)
- A program that gives colors as three numbers has them on both
  backgrounds. They were chosen for one.
- Two clients with different themes on one session cost two readings of the
  screen for each frame, and its program is told the colors of one of them.
- A session whose host was started before this decision keeps its dark
  colors in a light window until it is stopped and started again.
- A palette in each message that creates a session is one more thing that
  every client has to give, or to leave out.

## Alternatives considered

- **Frames with the names of the colors, resolved by the client.** The
  client would change theme alone, and the host would read the screen once
  for all. It is the cleaner split, and costs a new encoding of the cells,
  which every client then has to resolve, for a gain that shows only when
  clients disagree. Left for the day the encoding changes for another
  reason.
- **One palette for a session.** Simpler. A phone and a desktop would then
  fight over it, as they do over the size, where nothing better is
  possible. Here something is.
- **Changing the colors in the client,** from each of the known dark ones
  to its light counterpart. It would also change what the program asked for
  as three numbers when the two happen to be equal.
- **A light window around a terminal that stays dark.** Nothing to decide,
  and not what was asked.

## References

- `Palette` in `crates/gypaete-term/src/color.rs`; messages `Palette`,
  `ClientMessage` and `ToHost` in `crates/gypaete-proto/proto/gypaete.proto`.
- `each_client_has_its_own_colors` in `crates/gypaete-host/tests/host.rs`.
