# ADR-0016: The session host owns the terminal state

- Status: Accepted
- Date: 2026-12-22, accepted on 2026-12-23
- Supersedes: [ADR-0006](0006-session-host-process.md)

## Context

[ADR-0006](0006-session-host-process.md) gave each session a host process
that holds the pseudo-terminal, so that agents survive a restart of the
daemon. It kept the host minimal: forward bytes, keep a bounded buffer of
recent output, report the exit. The daemon ran the terminal emulator and,
after a restart, rebuilt each terminal's state by replaying the host's buffer.

Preparing milestone 1 showed that this cannot meet the milestone's exit
criterion, "reattaching shows the exact screen", for the sessions that matter
most:

- A program sets part of its state once, when it starts. The version of
  Claude Code installed on the owner's machine on 2026-12-22 switches to the
  alternate screen and asks for mouse events in its first output. An agent
  that runs for hours prints far more than any bounded buffer holds, so by the
  time a daemon restarts, those first bytes are gone and the rebuilt terminal
  does not know about either mode. The one defect found in the first working
  session was of that kind: a mode that the terminal did not honour.
- Keeping everything is not an option: output is unbounded.
- The daemon could hand the host a description of the state before the host
  discards old output. `alacritty_terminal` 0.26 cannot export its state
  completely: the screen that is not displayed, the scrolling region, the tab
  stops and the keyboard mode stack are private. Such a description would be
  approximate, and the approximation would show exactly when a restart
  happens.

## Decision

The session host owns the terminal state. It holds the pseudo-terminal, runs
the emulator, and serves the grid to the daemon
([ADR-0015](0015-clients-pull-grid-updates.md)). The daemon keeps no terminal
state: it knows which sessions exist, starts and finds their hosts, and relays
between clients and hosts.

What stays from ADR-0006:

- one host process per session;
- the host outlives the daemon that started it, and a daemon that starts looks
  for the hosts already running;
- the protocol between daemon and host is versioned and kept backward
  compatible, because an old host must work with a newer daemon;
- a reboot is out of scope: processes are gone, and sessions are relaunched
  with the agent's own resume where it has one.

The host is not a separate program. It is the `gypaete` binary started in
host mode by the daemon, so a host always runs the same code as the daemon
that started it.

## Consequences

- The state of a terminal never moves from one process to another. After a
  daemon restart the screen is exact because nothing was rebuilt.
- A daemon restart costs the same whatever the sessions hold: there is no
  replay.
- The daemon is smaller, and its crash loses no terminal content.
- A fix in the emulator reaches the sessions started after the upgrade, not
  the ones already running.
- The host is no longer "small and dull": it parses everything the program
  prints. A fault in the emulator can take down the session it serves, and
  only that one.
- The host protocol carries the grid, so it is as large as the part of the
  client protocol that concerns terminals, and it has to stay compatible for
  as long as a host can live. The rules of
  [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md) are what
  makes that manageable; a host too old for a daemon would have to be refused,
  which amounts to losing the session.
- Each session parses its output in its own process, so sessions do not
  compete for one thread.
- Memory for the scrollback is held once per session, in its host.

## Alternatives considered

- **Keep ADR-0006 and replay a larger buffer.** Exact only while a session's
  whole output fits in the buffer.
- **Keep ADR-0006 and store checkpoints in the host.** The daemon would
  periodically describe the emulator's state as escape sequences, which any
  later version could replay. The host would stay minimal and emulator fixes
  would reach running sessions. Rejected because the description cannot be
  complete (see Context), and because it brings a serializer, a rule for
  cutting the stream between two sequences, and a second code path that only
  runs after a crash.
- **An emulator in both processes.** The daemon keeps one for its own needs
  and the host one for survival. Twice the memory and the parsing, and two
  states that can differ.

## References

- [ADR-0006](0006-session-host-process.md), which this record replaces.
- The private fields are in `alacritty_terminal` 0.26.0, `src/term/mod.rs`,
  struct `Term`: `inactive_grid`, `scroll_region`, `tabs`,
  `keyboard_mode_stack`.
