# ADR-0019: The daemon is replaced on request, and tells which build it is

- Status: Proposed
- Date: 2026-12-23
- Refines: [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md)

## Context

The daemon outlives every client
([ADR-0002](0002-daemon-per-machine-with-thin-clients.md)), and sessions
outlive the daemon, because each one lives in a host process
([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). The protocol
grows by additions that an older peer ignores
([ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md)), so a client
works with a daemon older than itself, less what that daemon does not know.

Two things were missing.

Nothing told a client that the daemon is older. The handshake carries the
name and the version of each program, and every build between two releases
has the same version. On 2026-12-23 the owner built the checkout and opened
the window, which connected to a daemon started seventy minutes before from
an earlier build. Nothing said so: what that daemon did not know was simply
not there.

Nothing replaced a daemon either, short of ending the process whose
identifier is in `daemon.lock`. That is a number to look up and a command to
know, for something that happens at every upgrade.

What a build is, on the machines this runs on:

- A program built again by cargo is written to the same path, with another
  modification time.
- A program built by Nix is installed under a path of its own in the store,
  where every file has the same modification time.

## Decision

**The daemon tells which build of its program it is, in its answer to the
handshake.** The build is a text: the real path of the file of the program,
its length and its modification time, read when the daemon starts. It means
nothing by itself and is only compared for equality. The same function makes
it for the daemon and for a client.

**A client on the same machine compares it with the program it would start a
daemon with.** That is the `gypaete` next to the window, or the `gypaete`
command itself. When the two differ, the daemon is another build. A daemon
that tells no build is another build as well: it is too old to tell. A client
that cannot look at its program, because it is only a name on the `PATH`,
compares nothing.

**The daemon stops when a client asks it to.** A new request, `StopDaemon`,
is answered and then obeyed. The daemon first stops taking clients in and
removes its socket, then hangs up on the clients it has, and lets go of the
hosts. In that order, so that a client that is hung up on and connects again
finds no daemon, and starts the next one, instead of meeting the old one on
its way out. Each connection is closed once what was queued for it is
written, the answer among it; the process of a daemon can still end before
that, so a client that is hung up on while it waits for the answer takes the
hang-up for it. The sessions are not touched: the next daemon finds their
hosts, as after a crash.

**Nothing replaces a daemon by itself.** A client that finds a daemon of
another build says so and offers to replace it:

- The window shows it where its buttons are, with "Restart the daemon".
- `gypaete list` adds a note.
- `gypaete daemon stop` stops the daemon, and `gypaete daemon restart` stops
  it and starts the one of that program.

Replacing is stopping: whoever connects next starts a daemon, as whoever
connects first always did.

## Consequences

- An upgrade is one click or one command, and no session ends. Tried on
  2026-12-23 with a debug build and one idle session: `gypaete daemon
  restart` returned in 5 ms, and the session took input afterwards.
- The other clients of the daemon are hung up on. A window connects again by
  itself; a `gypaete attach` ends, saying that the connection was lost, and
  has to be run again.
- What the hook of an agent reports while no daemon runs is lost: a hook
  starts no daemon. The status of that session is right again at its next
  report.
- A host stays the build that started it until its session ends. The
  protocol between daemon and hosts has to stay compatible across builds,
  which ADR-0016 already asks.
- "Another build" says neither older nor newer. Two installations that share
  a runtime directory, such as a released Gypaete and a development build,
  each find the daemon of the other to be another build, and would each
  replace it if asked. Giving them separate runtime directories is the
  answer; nothing does it yet.
- The build is told by the file, not by its contents: the same program
  installed in two places is two builds. That errs towards saying it, which
  costs a notice.
- A daemon older than this record does not know the request. It has to be
  ended by its process identifier, once; the window and the command line
  say so, with the number.
- When clients connect from other machines (milestone 4), who may stop the
  daemon has to be decided with what a paired device is allowed: a remote
  client cannot start it again.
- When the daemon runs as a service (planned), restarting it is the job of
  the service manager. This request then has to agree with it.

## Alternatives considered

- **Replace the daemon when a client of another build connects.** No click.
  But opening a window would hang up on every other client without anyone
  asking, two installations sharing a runtime directory would replace each
  other's daemon in turn, and an older program would silently take the place
  of a newer daemon.
- **Compare version numbers.** Already in the handshake. Every build between
  two releases has the same one, which is the case that was met.
- **Stamp an identifier in the program when it is built**, a revision or a
  date. It needs a build script. A date makes two builds of the same sources
  differ, which the Nix package is meant not to do; a revision says nothing
  of a tree with changes that are not committed, and a Nix build of
  `path:.` has no revision to read.
- **Send a signal to the process named in `daemon.lock`.** It works with
  every daemon ever built and adds nothing to the protocol. But it is
  specific to Unix, it cannot be tried by the tests that run a daemon inside
  the test process, it ends the daemon without an order between turning
  clients away and hanging up, and it does nothing for a daemon on another
  machine.
- **A request that describes the daemon, instead of a field of the
  handshake.** More room for later. One more exchange at every connection,
  for something each side already says once.

## References

- [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)
