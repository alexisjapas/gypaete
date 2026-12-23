# ADR-0019: The daemon is replaced on request, and tells which build it is

- Status: Accepted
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
finds no daemon, instead of meeting the old one on its way out. Each
connection is closed once what was queued for it is written, the answer
among it; the process of a daemon can still end before that, so a client
that is hung up on while it waits for the answer takes the hang-up for it.
The sessions are not touched: the next daemon finds their hosts, as after a
crash.

**The daemon that replaces another takes the place itself.** `gypaete daemon
--replace` first takes the lock that serializes the start of daemons. Then
it asks the daemon that runs to stop, waits for it to hang up and to let go
of the lock of the directory, and starts. A client that is hung up on
connects again and, finding no daemon, starts the one of its own program,
as a client always did. That one waits on the first lock, finds the place
taken and ends, and the client connects to the daemon that was asked for.
Which daemon comes next is decided by whoever asked for it, not by the
first client to connect again. With no daemon to replace, `--replace`
starts one.

**A daemon tells which builds it took the place of**, in the same answer to
the handshake: the build of the daemon it replaced, then those that daemon
had replaced itself, the last one first. Its own build is never among them:
the same program started again replaced nothing, and a build that comes back
is the daemon again. A client whose program is one of those builds knows
which of the two is out of date: itself.

**A host tells the daemon which build it is**, in its own answer to the
handshake, and the daemon says of each session whether its host is another
build than the daemon. A host that tells no build is another build: it is
too old to tell. A daemon that could not look at its own program says it of
no session.

**Nothing replaces a daemon by itself.** A client says what it found:

- The window shows that the daemon is another build where its buttons are,
  with "Restart the daemon". When that daemon replaced the build of the
  window, the window says that its build was replaced, to close it and to
  open Gypaete again, and offers nothing: restarting would bring back what
  was replaced. Since
  [ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)
  it opens the next build itself, when that build is where the window was
  started from. In its list, a session whose host is another build than the
  daemon says so.
- `gypaete list` adds a note for either case, and one that names the
  sessions whose host is another build than the daemon.
- `gypaete daemon stop` stops the daemon. `gypaete daemon restart` replaces
  it by the daemon of that program, whichever replaced the other before:
  typed, it is a request.

## Consequences

- An upgrade is one click or one command, and no session ends. Tried on
  2026-12-23 with a debug build, two copies of it standing for two builds,
  and two idle sessions: `gypaete daemon restart` returned in 20 to 23 ms
  each of eight times, typed with one copy or the other, and both sessions
  were listed afterwards, each with the host it was started with.
- The other clients of the daemon are hung up on. A window connects again by
  itself, to the daemon that was asked for; a `gypaete attach` ends, saying
  that the connection was lost, and has to be run again.
- What the hook of an agent reports while no daemon runs is lost: a hook
  starts no daemon. The status of that session is right again at its next
  report.
- A host stays the build that started it until its session ends. The
  protocol between daemon and hosts has to stay compatible across builds,
  which ADR-0016 already asks. What changed in the host since is not in
  that session: the list says which sessions those are, and only a session
  started again has the new host. Nothing starts one again for the user.
- "Another build" says neither older nor newer, until one replaced the
  other. Two installations that share a runtime directory, such as a
  released Gypaete and a development build, each find the daemon of the
  other to be another build. The one that was replaced is told so, and its
  window no longer offers to replace the daemon; its `gypaete daemon
  restart` still does. Giving them separate runtime directories is the
  answer; nothing does it yet.
- What a daemon replaced is known to that daemon alone, which hands it to
  the daemon that replaces it: at most 16 builds, and nothing is written. A
  daemon that starts after the one before was stopped, ended or lost
  replaced nothing, and a client of an older build is then offered to
  restart it, as before.
- A client built before this was decided does not read what the daemon
  replaced. Its window still offers to restart the daemon, which brings its
  own build back.
- The build is told by the file, not by its contents: the same program
  installed in two places is two builds. That errs towards saying it, which
  costs a notice.
- A daemon older than this record does not know the request. It has to be
  ended by its process identifier, once; the window and the command line
  say so, with the number.
- When clients connect from other machines (milestone 4), who may stop the
  daemon has to be decided with what a paired device is allowed: a remote
  client cannot start it again.
- If the daemon runs as a service one day (an
  [idea for later](../ideas.md#the-daemon-as-a-service), not a plan),
  restarting it is the job of the service manager. This request then has to
  agree with it.

## Alternatives considered

- **Replace the daemon when a client of another build connects.** No click.
  But opening a window would hang up on every other client without anyone
  asking, two installations sharing a runtime directory would replace each
  other's daemon in turn, and an older program would silently take the place
  of a newer daemon.
- **Stop the daemon, and let whoever connects next start one.** What this
  record first said, and what was built first: replacing was stopping. But
  every client that is hung up on starts the daemon of its own program.
  After an upgrade, a window of the build before can be the first to do it,
  and then brings back the daemon that was just replaced.
- **Tell which of two builds is the newer one from their dates.** Every file
  of the Nix store has the same modification time, and a program that is
  installed again can be an older one. What is known for certain is which
  build was asked to take the place of which.
- **Give clients the build of each host, for them to compare.** The daemon
  knows both builds, and what a client shows is only whether they differ.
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
