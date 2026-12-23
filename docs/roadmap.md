# Roadmap

Milestones are ordered so that each one ends with something usable every day,
and so that the riskiest technical assumptions are tested first. A milestone is
finished when its exit criterion is met, not when its list is ticked.

**Current status: milestone 0 done; milestone 1 implemented, its decisions
accepted, not proven in daily work yet.** Nothing beyond milestone 1 is
implemented.

| # | Milestone | Exit criterion |
|---|---|---|
| 0 | Foundations | Latency and memory measured, budgets set |
| 1 | Daemon and sessions | You close the UI and the agents keep running |
| 2 | Worktrees and status | Gypaete replaces your current setup |
| 3 | Review | You review without leaving the tool |
| 4 | Remote and Android | You unblock an agent from your phone |
| 5 | Inter-agent rooms | The summary scenario works and stops by itself |
| 6 | GitHub and CI | The loop closes without a browser |
| 7 | Afterwards | Not a single milestone; see below |

## 0. Foundations

**Status: done. The exit criterion was met on 2026-12-22, and the first CI run
passed the same day.**

The goal is to remove the largest technical risk before building on it: does a
GPUI application with an embedded terminal behave well on NixOS?

- Cargo workspace, Nix flake with a development shell, CI.
- License files, contribution guide, architecture decision records.
- Prototype: one GPUI window on NixOS running Claude Code in a terminal
  (`gypaete-term` for PTY and emulation, `gypaete-desktop` for the window).

**Exit criterion:** input latency and memory are measured on the prototype, and
budgets are written down for later milestones to defend. No budget is fixed
before it has been measured.

What came out of it:

- The answer to the question is yes, on the one configuration tried: NixOS
  under Wayland with a Vulkan adapter. The flake provides what GPUI needs, as
  a development shell and as a package.
- The measurements and the budgets are in [performance.md](performance.md).
- A first working session of Claude Code ran in the prototype the same day.
  It showed one defect: the wheel moved through the input history instead of
  scrolling, because the terminal did not report mouse events to programs
  that ask for them. Mouse reporting was added, with tests that reproduce the
  case. Nothing else was reported in that session.
- An unplanned finding: this repository uses git's SHA-256 object format, and
  released versions of Nix cannot read such a repository. The repository keeps
  that format ([ADR-0013](adr/0013-sha-256-repository-format.md)); the
  workaround and its costs are in
  [CONTRIBUTING.md](../CONTRIBUTING.md#why-path).

## 1. Daemon and sessions

**Status: implemented on 2026-12-23, and the three decisions it rests on
accepted the same day. Whether it holds up in daily work is still to be
seen.**

Introduces the process architecture everything else depends on. See
[ADR-0002](adr/0002-daemon-per-machine-with-thin-clients.md) and
[ADR-0006](adr/0006-session-host-process.md).

- The daemon (`gypaete daemon`) and the versioned client protocol over a
  local socket.
- Session host processes that keep agents alive across daemon restarts.
- Attach and detach from the desktop client; several sessions at once.
- The CLI (`gypaete`): list, create, attach, close.
- Open decisions to settle here, each with an ADR: the wire format, and whether
  clients receive raw terminal output or grid updates.

**Exit criterion:** you close the UI, and restart the daemon, and the agents
keep running; reattaching shows the exact screen.

What came out of it:

- The exit criterion is checked by tests rather than by hand. One closes the
  window and opens another on the same session. Another kills the daemon
  outright and compares the screen and the input modes a client gets from the
  next daemon with what it had before. See
  [architecture.md](architecture.md#testing-strategy).
- The two open decisions are settled by
  [ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md)
  (Protocol Buffers) and [ADR-0015](adr/0015-clients-pull-grid-updates.md)
  (grid updates, which the client asks for). The owner accepted the second
  one on a condition: the clients of a session share one scroll position
  today, and each must be able to get its own later.
- An unplanned decision: the exact screen cannot be rebuilt from a bounded
  buffer of recent output, as ADR-0006 planned, so the host keeps the terminal
  state itself.
  [ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md) records
  that and supersedes ADR-0006.
- The daemon is not a program of its own: `gypaete daemon` and `gypaete host`
  are commands of the one `gypaete` program. Clients start the daemon when
  none runs.
- Typing through the daemon costs about 0.6 ms more than in the prototype and
  stays within the budgets; see [performance.md](performance.md).
- What it leaves out is listed in
  [architecture.md](architecture.md#known-gaps).

## 2. Worktrees and status

Makes Gypaete usable as the daily driver. See
[ADR-0003](adr/0003-pty-first-agent-integration-with-hook-based-status.md) and
[ADR-0010](adr/0010-worktree-model.md).

- Repository registry.
- Worktree creation and removal, with a per-repository setup script.
- Launching an agent in a worktree.
- Claude Code hooks reporting status: working, waiting, done.
- Dashboard of all sessions and their status; desktop notifications when an
  agent starts waiting or finishes.
- Then Codex as the second agent. Adding it is what validates the agent adapter
  abstraction; one agent proves nothing about it.

**Exit criterion:** you use Gypaete instead of your current setup for real
work.

## 3. Review

- Diff view per worktree, against the base branch.
- Comments on specific lines, sent back to the agent as feedback.
- Commit and push from the tool.

**Exit criterion:** you review an agent's work and send it corrections without
leaving the tool.

## 4. Remote and Android

See [ADR-0007](adr/0007-iroh-for-remote-transport-and-pairing.md) and
[ADR-0008](adr/0008-android-client-on-shared-rust-core.md).

- iroh transport for the client protocol.
- Pairing by QR code; listing and revoking paired devices.
- Android supervision client: session status, the agent's terminal, sending a
  prompt, answering a permission request.
- The daemon running on a VPS, and the desktop client connected to more than
  one daemon.

**Exit criterion:** you unblock a waiting agent from your phone, away from your
network.

## 5. Inter-agent rooms

See [ADR-0011](adr/0011-mediated-rooms-for-inter-agent-communication.md).

- Rooms: select existing sessions, give an instruction, a round budget and a
  rapporteur.
- Daemon-routed turn-taking, with live view, pause and stop.
- The CLI commands agents use to reply.

**Exit criterion:** two sessions that each discussed a problem with you reach a
consolidated summary, and the room stops by itself, whether they agree or not.

## 6. GitHub and CI

See [ADR-0009](adr/0009-git-and-github-through-clis-behind-traits.md).

- Pull request creation and status.
- CI status and logs.
- Sending a CI failure or a review comment back to the agent that owns the
  worktree.

**Exit criterion:** a change goes from agent to merged pull request without
opening a browser.

## 7. Afterwards

Not ordered among themselves yet, except that macOS comes early and native
Windows comes last. The code is kept free of Linux-only assumptions outside
platform modules from the start so that these ports stay cheap.

- macOS.
- Push notifications on Android. They go through Google's push service, so they
  need a small relay; how to reconcile that with "no account" is to be designed
  then.
- Native Windows.
- A structured mode through a protocol such as ACP, in addition to the
  pseudo-terminal mode: a unified conversation view, which is also what makes a
  phone screen comfortable.
- A minimal editor for small touch-ups.
- Plugins.

Also expected, but not placed on the roadmap yet:

- A scroll position for each client attached to a session, required by the
  owner on 2026-12-23 when accepting
  [ADR-0015](adr/0015-clients-pull-grid-updates.md). Today the clients of a
  session share one. The protocol needs no change; the work is in the session
  host.
- Gemini CLI and OpenCode adapters. They come after Codex; where exactly
  depends on how cheap the second adapter turns out to be in milestone 2.
- An iOS client, reusing the shared client core built for Android.
- A simple project tracker, requested by the owner on 2026-12-22: the tasks to
  do, in progress and done, in the same place as the agents that work on them.
  The worktree model already makes the task the unit of work
  ([ADR-0010](adr/0010-worktree-model.md)), so a task would naturally carry
  its worktree, its session and its pull request. Its scope is not defined
  yet, in particular whether tasks live only in Gypaete or mirror GitHub
  issues.
