# ADR-0006: A host process per session for agent survival

- Status: Superseded by [ADR-0016](0016-the-session-host-owns-the-terminal-state.md)
- Date: 2026-12-22, superseded on 2026-12-23

## Context

Agents run very long tasks. The owner requires that they survive a restart of
the daemon: a daemon crash, or an upgrade, must not cost hours of agent work.
Stability ranks first among the project's qualities.

A pseudo-terminal ties the program running inside it to the process that holds
its controlling end. When that process exits, the program receives a hang-up
and normally terminates. If the daemon held the pseudo-terminals, its life
would be the agents' life.

## Decision

Each session runs under its own small host process, `gypaete-host`. The host
creates the pseudo-terminal, starts the agent in it, and then only:

- forwards bytes between the pseudo-terminal and the daemon;
- keeps a bounded buffer of recent output;
- reports the child's exit.

The daemon talks to each host over a local socket. When the daemon starts, it
discovers the hosts that are still running, reattaches, and rebuilds each
terminal's state from the host's buffer.

The host is kept minimal so that it rarely needs replacing, and its protocol
with the daemon is versioned and kept backward compatible, because a host
outlives the daemon that started it.

A reboot is out of scope for this mechanism. After a reboot the daemon restores
the session list from its database and relaunches agents with their own session
resume where they have one.

## Consequences

- The daemon can crash or be upgraded without killing any agent.
- A fault in one session's host affects that session only.
- One extra process per session. With a handful of sessions the cost is
  negligible; it would need revisiting for hundreds.
- A second, long-lived protocol to keep compatible across versions.
- Host discovery and cleanup of dead hosts must be robust: a stale socket must
  not be mistaken for a live session.
- The Windows implementation, on ConPTY, remains to be validated.

## Alternatives considered

- **The daemon holds the pseudo-terminals.** Simplest. Rejected: every daemon
  restart kills every agent.
- **Hand file descriptors to the service manager and take them back.** No extra
  process. Rejected: specific to one service manager on one platform.
- **Re-execute the daemon in place on upgrade, keeping descriptors.** Covers
  upgrades but not crashes.
- **One host shared by all sessions.** Fewer processes, but its crash loses
  everything, which defeats the purpose.
- **An existing detach tool (tmux, dtach, abduco, shpool) as the host.** Proven
  pattern, less code. Rejected to avoid an external runtime dependency and to
  keep control of the buffer and protocol, and for lack of native Windows
  support.

## References

- OxiMux uses "an out-of-process PTY relay daemon (survives relaunch)",
  according to its [README](https://github.com/nhtera/OxiMux) (December 2026).
