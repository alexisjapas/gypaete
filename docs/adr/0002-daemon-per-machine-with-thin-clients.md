# ADR-0002: One daemon per machine with thin clients

- Status: Accepted
- Date: 2026-12-22

## Context

Three requirements point the same way:

- A phone must be able to reach the agents running on a workstation or a VPS.
  A VPS has no window, and a phone cannot reach state that lives inside a
  desktop application.
- Agents work on very long tasks. They must keep running when the window is
  closed and when the UI crashes.
- One client should be able to supervise agents on several machines.

High stability is a stated priority, ahead of features.

## Decision

Each machine runs one headless daemon, `gypaeted`, per user. The daemon owns
all durable state: sessions, worktrees, git state, rooms, the database.

The desktop application, the Android application and the CLI are clients. They
speak a single versioned protocol, over a local socket on the same machine and
over iroh ([ADR-0007](0007-iroh-for-remote-transport-and-pairing.md))
otherwise. The messages are identical on both transports. A desktop client can
be connected to several daemons.

The daemon is built from the first milestone that manages sessions (milestone
1), not retrofitted. The milestone 0 prototype has no daemon: the desktop
application runs the terminal core in-process. That is temporary, and the
terminal core is kept free of UI dependencies so it can move.

## Consequences

- Closing or crashing the UI has no effect on agents. Combined with
  [ADR-0006](0006-session-host-process.md), neither has restarting the daemon.
- Local and remote use share one code path, so remote access is exercised
  constantly instead of being a rarely tested add-on.
- A VPS deployment needs nothing more than the daemon.
- Every feature has to go through the protocol. There is no shortcut where the
  UI reaches into state directly, which slows down early features.
- The protocol needs versioning discipline, because clients and daemons are
  upgraded independently.
- Terminal rendering now crosses a process boundary. Its latency must be
  measured in milestone 1 against the budget set in milestone 0.

## Alternatives considered

- **A desktop application with remote access added on.** Fastest way to a first
  usable version. Rejected because moving state out of a UI process afterwards
  means rewriting most of it, and because it does not cover the VPS case.
- **tmux as the session layer.** It already solves detaching and surviving. It
  would add an external dependency, give no structured state to build status,
  rooms or a phone client on, and has no native Windows story.
- **Remote access through SSH only.** No daemon to write, but no phone client
  worth the name and no way to supervise several machines in one view.

## References

- OxiMux separates a relay daemon for terminals from its GUI and adds a
  headless host mode, according to its
  [README](https://github.com/nhtera/OxiMux) (December 2026).
