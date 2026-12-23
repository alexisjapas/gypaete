# Architecture

This document describes how Gypaete is put together and why. Each structuring
choice has an [architecture decision record](adr/README.md) with the
alternatives that were rejected; this document links to them rather than
repeating them.

**Read this first:** Gypaete is at milestone 1. What exists today is the
skeleton of the target architecture, for plain terminal sessions on one Linux
machine: a daemon, one host process per session, a protocol over a local
socket, a command-line client and a desktop client. There is no agent
integration, no worktree management, no database, no remote access yet.
Everything below describes the target architecture unless it is explicitly
marked **exists today**. Names of commands and environment variables that do
not exist yet are provisional.

Milestone 1 rests on three decisions accepted on 2026-12-23:
[ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md),
[ADR-0015](adr/0015-clients-pull-grid-updates.md) and
[ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md), which
supersedes [ADR-0006](adr/0006-session-host-process.md). ADR-0015 was accepted
on one condition: the scroll position that the clients of a session share
today must be able to become each client's own.

## Overview

One daemon per machine owns everything that must outlive a window: agent
sessions, worktrees, git state, rooms, and the database. The desktop
application, the Android application and the CLI are clients of that daemon and
speak the same versioned protocol, over a local socket on the same machine or
over iroh from anywhere else.
([ADR-0002](adr/0002-daemon-per-machine-with-thin-clients.md))

```mermaid
flowchart LR
  subgraph machine["One machine (workstation or VPS)"]
    daemon["gypaete daemon"]
    db[("SQLite<br/>planned")]
    h1["gypaete host<br/>session 1"]
    h2["gypaete host<br/>session 2"]
    a1["claude<br/>in a PTY"]
    a2["codex<br/>in a PTY"]
    daemon --- db
    daemon <-->|host socket| h1
    daemon <-->|host socket| h2
    h1 --- a1
    h2 --- a2
    a1 -.->|hooks| daemon
    a2 -.->|hooks| daemon
  end
  desktop["Desktop client<br/>GPUI"] <-->|local socket| daemon
  cli["CLI"] <-->|local socket| daemon
  phone["Android client"] <-->|"iroh: QUIC, end-to-end encrypted"| daemon
```

The mobile requirement is what forces this shape. A phone cannot reach state
that lives inside a desktop window, and a VPS has no window at all. Once the
state lives in a daemon for the phone's sake, making the desktop a client of
the same daemon costs little and buys stability: the UI can crash or be closed
without consequence.

## Processes

There are two programs. `gypaete` is the command-line client, and also runs
the daemon (`gypaete daemon`) and the session hosts (`gypaete host`, which only
the daemon starts). `gypaete-desktop` is the desktop application. One program
for the daemon, the hosts and the CLI means one file to install, and a daemon
that can always start hosts of its own version.

### Daemon (`gypaete daemon`)

One per machine and per user. In the target architecture it owns the session
registry, the worktrees it created, the room router, the endpoint that agent
hooks report to, and the SQLite database. It has no UI.

**Exists today:** the session registry. The daemon starts a host for each new
session, relays requests and events between clients and hosts, and tells
clients which sessions exist. It keeps nothing on disk except the number of
the next session: when it starts, it finds the sessions that are running by
connecting to the host sockets in its runtime directory.

A client that finds no daemon starts one, which then outlives it. Running it
as a systemd user service, installed by a home-manager module shipped in the
flake, is planned.

A desktop client connecting to several daemons at once, for example the one on
the workstation and the one on a VPS, is planned.

### Session host (`gypaete host`)

**Exists today.** One process per session. It creates the pseudo-terminal,
starts the program in it, and keeps the state of its terminal: the screen, the
scrollback, the input modes. It answers one daemon at a time.
([ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md), which
superseded [ADR-0006](adr/0006-session-host-process.md))

It exists because of a property of pseudo-terminals: when the process holding
the controlling end goes away, the program running inside receives a hang-up
and normally dies. If the daemon held the pseudo-terminals itself, every daemon
crash or upgrade would kill every agent.

ADR-0006 planned a host that only forwards bytes and remembers a bounded
amount of recent output, from which a new daemon would rebuild the screen.
That cannot give back the exact screen: a mode a program set once at startup
is gone as soon as the buffer has wrapped. The host therefore runs the
terminal emulator itself, and a new daemon simply asks it for the screen. The
cost is a host that is less small and dull than planned: an emulator bug now
lives in the process that must not die. Its protocol with the daemon is
versioned separately from the client protocol, because a host started by an
old daemon must keep working with a newer one.

### Clients

- **Desktop** (`gypaete-desktop`, **exists today**): a GPUI application
  ([ADR-0004](adr/0004-gpui-for-the-desktop-ui.md)) showing the list of
  sessions and the terminal of the selected one. It holds no state of its own
  beyond view state: closing the window ends no session, and the next window
  finds them all.
- **Android**, planned: a Kotlin and Jetpack Compose application on top of the
  shared Rust client core
  ([ADR-0008](adr/0008-android-client-on-shared-rust-core.md)).
- **CLI** (`gypaete`, **exists today** for humans): `list`, `new`, `attach`
  and `close`. `gypaete attach` shows a session in the terminal it is run
  from and leaves it running when detached. Commands for agents (hooks
  reporting status, replies in rooms) are planned.

All three use `gypaete-client`, a Rust library that implements the connection,
the protocol and the synchronization of state (**exists today**). Writing that
logic once is the reason the Android application is a thin UI over Rust rather
than a separate implementation.

### Files of a running daemon

**Exists today.** A daemon is identified by its runtime directory:
`$GYPAETE_RUNTIME_DIR` if set, else `$XDG_RUNTIME_DIR/gypaete`, else
`$XDG_STATE_HOME/gypaete/run`, else `~/.local/state/gypaete/run`. Gypaete
creates it readable by its owner only.

| File | What it is |
|---|---|
| `daemon.sock` | The socket clients connect to. |
| `daemon.lock` | Locked by the daemon for as long as it runs, which is what makes it one per directory. Holds its process identifier. |
| `daemon.starting` | Locked by a daemon while it starts, so that a client waiting for one knows when it is ready. |
| `daemon.log` | What a daemon started by a client logs, and its hosts with it. Nothing trims it yet. |
| `next-session` | The number of the next session. Sessions are numbered from 1 and a number is never used twice. |
| `hosts/<session>.sock` | The socket of a session's host. The host removes it when it ends; a daemon that finds nobody listening on one at startup removes it too. |

### Threads

**Exists today.** The daemon, the hosts and the client library use plain
threads and blocking input and output, with no asynchronous runtime. In each
process one thread owns the state and handles events one at a time, taken
from a bounded queue: a request, a message from a host, a connection that
ended. Each connection has a thread that reads and a thread that writes.
Nothing polls and nothing wakes up on a timer.

A peer that stops reading is never waited for. What is sent to it goes to a
bounded queue, and a peer whose queue is full is disconnected: a stuck client
cannot slow down the daemon or the other clients, and it gets the current
screen again when it reconnects.

## Protocol and transports

There is one protocol, defined in `gypaete-proto`, and two transports:

- **Local, exists today:** a Unix domain socket in the daemon's runtime
  directory, which only its owner can enter. A named pipe on Windows is
  planned.
- **Remote, planned:** an iroh connection
  ([ADR-0007](adr/0007-iroh-for-remote-transport-and-pairing.md)).

The messages are the same on both. A feature that works locally works remotely
without extra code, and remote access cannot become a second-class path that
rots.

**Exists today:**

- **Wire format**
  ([ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md)).
  Messages are Protocol Buffers, each preceded by its length on four bytes,
  and limited to 16 MiB. The schema is
  `crates/gypaete-proto/proto/gypaete.proto`; the rest of the code base sees
  Rust types of our own, not the generated ones. A connection opens with a
  handshake in which each side names the protocol versions it speaks, because
  clients and daemons are upgraded independently: a phone application updates
  on its own schedule, and a daemon on a VPS may lag behind the desktop. The
  schema grows by adding fields and messages, which an older peer ignores.
- **What a client receives of a terminal**
  ([ADR-0015](adr/0015-clients-pull-grid-updates.md)). Not the bytes the
  program wrote, but the screen: the rows that changed since the last frame
  that client got, with the cursor and the input modes. A client asks for its
  next frame and is answered when the screen differs from what it has. A
  client that draws slowly therefore skips states instead of falling behind,
  and one that connects late gets the exact current screen. Keys and mouse
  events are turned into bytes by the client, with the input modes it was
  sent.

Besides requests with replies, a client can subscribe to the list of
sessions, and is then told when one appears, changes or goes away. A client
attached to a session is also told when the program rings the bell or copies
to the clipboard.

The protocol between the daemon and a host has the same framing and
handshake, and its own version number.

## Sessions and survival

A session is one agent (or plain shell) running in a pseudo-terminal, with a
status, attached to a worktree. **Today** a session is a program in a
pseudo-terminal and nothing more: statuses and worktrees come with milestone 2.

| Event | Effect on a running agent | |
|---|---|---|
| The desktop window is closed, or the UI crashes | None. The daemon keeps tracking the session. | Exists today |
| A client loses its connection (phone goes offline) | None. On reconnection the client gets the current screen, then live updates. | Exists today, for local clients |
| The daemon crashes or is upgraded | None. Hosts keep the agents alive; the new daemon finds the hosts and asks each one for its screen. | Exists today |
| A host process crashes | That session's process is lost. Other sessions are unaffected. The conversation can be resumed as after a reboot. | Exists today, without the resume |
| The machine reboots | Processes are gone. The daemon restores the list of sessions from the database and relaunches them using the agent's own session resume (for example `claude --resume`), where the agent has one. | Planned |

The last row is a deliberate limit. Gypaete does not try to checkpoint
processes. It will record enough (agent kind, working directory, the agent's
own session identifier) to restart the conversation where the agent's native
resume allows it.

A session whose program ended stays in the list, with its last screen and its
exit status, until it is closed. A session can be watched by several clients
at once; they share one size, the last one asked for. They also share one
scroll position, which is a limitation to lift, not a choice: see
[Known gaps](#known-gaps).

While no daemon runs, the hosts keep their programs running and nothing is
lost, but nobody can reach them. A client that needs a daemon starts one: the
command-line client when it is next used, the desktop application as soon as
it loses its connection. If that fails, the desktop application says why and
tries again when asked to, not on a timer.

## Agent integration

### Pseudo-terminal first

Agents run as their vendors' own CLIs inside a pseudo-terminal, exactly as they
would in any terminal emulator.
([ADR-0003](adr/0003-pty-first-agent-integration-with-hook-based-status.md))

This keeps every feature of every agent's interface, works with anything that
runs in a terminal, and keeps authentication the vendor's business:
subscriptions and API keys both work because Gypaete never talks to a model
provider itself. A plain terminal session, with no agent, is the same mechanism
with a shell as the program.

The cost is that Gypaete does not understand the conversation. It sees
characters, not messages, tool calls or permission requests. A structured mode
through a protocol such as ACP is planned after v1 as an additional mode, not a
replacement.

### Status from hooks

Following progress needs at least three states per session: **working**,
**waiting** (for input or for a permission), **done** (turn finished, idle),
plus **exited**. Parsing the screen to guess them is fragile. Instead, Gypaete
uses the hook systems the agents already provide: commands the agent runs at
defined points of its life cycle.

The daemon passes a session identifier to the agent through its environment.
Each hook runs a small CLI command that forwards the event, tagged with that
identifier, to the daemon over the local socket. Planned, per agent:

| Agent | Mechanism | Notes |
|---|---|---|
| Claude Code | Hooks: `Notification` fires when it waits for input or permission, `Stop` when a turn ends, `UserPromptSubmit` when work starts | First adapter, milestone 2 |
| Codex | `notify` setting and hooks in its configuration | New or changed hooks must be reviewed and trusted by the user in Codex before they run |
| OpenCode | A JavaScript/TypeScript plugin module | Not a shell hook; needs its own small adapter |
| Gemini CLI | To be verified | No official documentation was checked yet |

Installing hooks means writing into an agent's configuration. That must be
visible, scoped and reversible: Gypaete shows what it writes, limits it to the
sessions it launches where the agent allows, and can remove it.

Signals that do not depend on any agent serve as a fallback and for plain
shells: the terminal bell, desktop-notification escape sequences, title
changes, and the exit of the child process.

Each agent is described by an adapter in `gypaete-agents`: how to launch it,
how to resume a session, which hooks to install, how to map its events to the
four states. The adapter boundary is validated in milestone 2 by adding Codex
after Claude Code.

## Terminal

**Exists today:** `gypaete-term`, a UI-agnostic crate that spawns a program in
a pseudo-terminal with `portable-pty` and maintains the terminal's state (grid
of cells, cursor, scrollback) with `alacritty_terminal`.
([ADR-0005](adr/0005-alacritty-terminal-and-portable-pty.md))

How it is organized:

- A `Terminal` owns the program, the pseudo-terminal and the emulator. Three
  threads serve it: one reads the program's output and feeds the emulator, one
  writes input, one ends a screen update that the program started and never
  finished. None of them polls: each blocks until it has something to do.
- The owner is told what happened through **events** (the screen changed, the
  title changed, the program exited), delivered to a callback.
- The owner reads the screen as a **snapshot**: a flat array of cells with
  their colors already resolved, the cursor, and the input modes the program
  asked for. A snapshot is refilled in place, so drawing frame after frame
  allocates nothing once warmed up. It is also the natural thing to send to a
  client that is not in the same process.
- Keys, pasted text and mouse events are turned into bytes by pure functions,
  given the input modes of the snapshot. The same functions decide where the
  wheel goes: to the program if it asked for the mouse, as cursor keys to a
  full-screen program that did not, to the terminal's own history otherwise.

**Exists today:** the session host is what runs a `Terminal`. When the screen
changed and a client is waiting for a frame, the host takes a snapshot and
sends the rows that differ from the last frame that client got. The client
library applies frames to a snapshot of its own, which the desktop
application draws with GPUI and `gypaete attach` redraws in the terminal it
runs in. The same pure functions encode the input on the client side.

The desktop application asks for a session at the first layout of its view,
when the size of the grid is known, so that the program never draws for a
size that was only a guess.

The crate has no UI dependency on purpose. The terminal state lives on the
daemon's side of the protocol, in the host, so that:

- a client that connects or reconnects, including a phone, gets the exact
  current screen instead of a blank terminal;
- several clients can watch the same session;
- the fallback status signals can be observed without any client attached.

Both third-party crates are wrapped: the rest of the code base sees
`gypaete-term`'s own types. If one of them has to be replaced, only this crate
changes.

## Worktrees

A git worktree is an additional working directory attached to the same
repository, checked out on its own branch, sharing the object store. Creating
one takes about as long as a checkout and no extra clone, and it lets several
agents change code at once without touching each other's files.

The model ([ADR-0010](adr/0010-worktree-model.md)): **one task = one worktree =
one branch = one main agent.** Extra terminals can be opened in the same
worktree.

A worktree isolates tracked files and nothing else. The design has to account
for what it leaves shared or missing:

- **Untracked and ignored files are not there.** A fresh worktree has no
  `.env`, no installed dependencies, no build output. Each repository therefore
  declares a setup script that Gypaete runs after creating a worktree.
- **Ports, databases, containers and global caches stay shared.** Two agents
  that both start the development server on the same port collide. v1 does not
  solve this; the setup script can assign distinct ports.
- **A branch can be checked out in only one worktree at a time.**
- **Build output is per worktree.** For Rust projects that means one `target/`
  directory each: more disk, and a cold build in every new worktree. Sharing a
  target directory or a compiler cache is left to the setup script.

On NixOS the environment question has a clean answer: a flake development shell
loaded by direnv in each worktree gives every agent the same pinned toolchain
without installing anything globally.

There is no container or VM isolation in v1.

## Git and GitHub

`gypaete-git`, planned, wraps the `git` command-line program behind an internal
trait, and GitHub operations go through the `gh` program behind a second trait.
([ADR-0009](adr/0009-git-and-github-through-clis-behind-traits.md))

Using the user's own `git` is the most reliable way to get worktrees right and
to respect the user's configuration, hooks, credential helpers and commit
signing. It also works with whatever repository format the user's git
supports: this very repository uses SHA-256 object names, which libgit2 cannot
read. Output is read from git's stable machine-readable formats. Changes in
a worktree are detected through filesystem notifications, not by running
`git status` on a timer.

The traits are there so that a faster read path (for example a pure-Rust git
library) or another forge can be added later without touching callers.

## Rooms

A room is a bounded conversation between sessions that already exist, routed by
the daemon, ending with a summary.
([ADR-0011](adr/0011-mediated-rooms-for-inter-agent-communication.md))

The motivating scenario: you discussed a design separately with two agents,
they reached different conclusions, and you want them to settle it and give you
one consolidated answer. Each agent keeps the full context of its own
conversation with you, which is the point of using existing sessions rather
than starting new ones.

```mermaid
sequenceDiagram
  participant U as User
  participant D as Daemon
  participant A as Agent A (rapporteur)
  participant B as Agent B
  U->>D: open room: A and B, instruction, round budget
  D->>A: instruction and reply instructions, typed into A's terminal when A is idle
  A->>D: reply, through the CLI
  D->>B: A's message, typed into B's terminal when B is idle
  B->>D: reply, through the CLI
  Note over D: one round used
  loop until both agree or the budget is used up
    D->>A: B's message
    A->>D: reply
    D->>B: A's message
    B->>D: reply
  end
  D->>A: write the summary, remaining disagreements included
  A->>D: summary
  D->>U: summary and full log
```

How it works:

- **Delivery.** The daemon types the message into the recipient's terminal, as
  a clearly labelled prompt, when the recipient's hooks report it idle. This
  works with any agent that runs in a terminal.
- **Reply.** The agent answers by running a CLI command. Every coding agent can
  run a command, which is why the CLI comes before an MCP server.
- **No direct link.** Agents never address each other. Every message goes
  through the daemon.

What prevents loops:

- **Turn-taking.** The daemon delivers one message to one participant at a time
  and waits for the reply.
- **A round budget.** Each room has a maximum number of rounds. Since the
  daemon is the only router and counts every delivery, the number of exchanges
  is bounded by construction, whatever the agents say.
- **A time limit per turn.** If a participant does not reply, the room pauses
  and the user is asked what to do.
- **A defined end.** When all participants declare agreement, or when the
  budget is used up, the designated rapporteur writes the summary. If they did
  not agree, the summary lists what remains open.
- **The human.** The user can watch the exchange live, pause it, stop it, or
  step in.

Messages from another agent are untrusted input for the agent that receives
them. They are labelled as such when delivered, and the receiving agent's own
permission system stays in force.

## Storage

Planned: the daemon keeps durable state in one SQLite database: repositories,
worktrees, sessions (agent kind, working directory, the agent's own session
identifier for resume, status history), rooms and their messages, paired
devices. One file, no server, transactional, easy to back up and to inspect.
Today there is no database: the running hosts are the list of sessions.

User configuration lives in text files, so it can be versioned and managed
declaratively, which matters on NixOS.

Terminal contents are not persisted. They live in memory, bounded by a
scrollback limit, and do not survive a reboot.

## Security model

- **Local clients.** The local sockets are in a directory that Gypaete creates
  for its owner only (**exists today**). Any process running as the same user
  can control the daemon, which is the same trust level as that user's shell.
  A program in a session can copy to the clipboard of the clients attached to
  it; nothing lets it read a clipboard.
- **Remote access is off by default** and enabled explicitly.
- **Identity is a key, not an account.** The daemon and each device have a key
  pair. Connections are authenticated by key and encrypted end to end. When a
  direct connection cannot be established, relay servers forward the encrypted
  traffic without being able to read it. No Gypaete-operated service is
  involved.
- **Pairing.** The desktop shows a QR code that contains the daemon's public
  identity and a single-use secret with a short lifetime. The phone scans it,
  connects, and presents the secret together with its own public key, which the
  daemon records. Later connections are authorized by that key alone. Paired
  devices can be listed and revoked.
- **What a paired device can do.** It can type into terminals, so it is
  equivalent to shell access as the user on that machine. A pairing code must
  be treated like a private SSH key until it expires.
- **Agent permissions are not bypassed.** Gypaete relays an agent's permission
  prompt; it does not auto-approve in v1.
- **Push notifications**, after v1, will go through a third-party push service
  and therefore a relay. Their design, including what content may leave the
  machine, is deferred to that milestone.

## Crate layout

| Crate | Role | Status |
|---|---|---|
| `gypaete-term` | Terminal core: pseudo-terminal (`portable-pty`) and emulation (`alacritty_terminal`). No UI dependency. | Exists today |
| `gypaete-proto` | Wire protocol: messages, framing, handshake, frames of a screen, and where a daemon keeps its files. | Exists today |
| `gypaete-host` | The session host, as a library. | Exists today |
| `gypaete-daemon` | The daemon, as a library. | Exists today (session registry) |
| `gypaete-client` | Shared client core: connection, protocol, state sync. Also exported to Kotlin through UniFFI. | Exists today; UniFFI in milestone 4 |
| `gypaete-cli` | Binary `gypaete`: the command-line client, `gypaete daemon` and `gypaete host`. | Exists today |
| `gypaete-desktop` | GPUI application, binary `gypaete-desktop`. | Exists today |
| `gypaete-agents` | Agent adapters and hook installers. | Planned, milestone 2 |
| `gypaete-git` | Git and GitHub layer. | Planned, milestones 2, 3 and 6 |

Dependency direction: UI crates depend on `gypaete-client`; `gypaete-client`
and `gypaete-daemon` depend on `gypaete-proto`; nothing below the UI depends on
GPUI. The daemon and the host are libraries so that tests can run them inside
the test process. A crate is created when it has code to hold, not before.

## Performance principles

The project's priority after stability is responsiveness: low input latency,
smooth rendering, small memory and CPU footprint. These principles are how that
is meant to be achieved. The measurements and the budgets are in
[performance.md](performance.md).

- **Event-driven, no polling.** Terminal output, hooks, filesystem changes and
  network messages arrive as events. Nothing wakes up on a timer to check
  whether something changed. An idle Gypaete should consume no CPU.
- **Draw only on change.** The UI renders a frame when something visible
  changed, not continuously.
- **State in the daemon, a thin UI.** The UI holds what it displays, so its
  memory stays proportional to what is on screen.
- **Bounded memory.** Scrollback and buffers have explicit limits.
- **Measure, then budget.** Milestone 0 measured input latency, frame cost,
  idle CPU and memory on the prototype and wrote budgets down. Later
  milestones defend them with the same measurements. A budget is never set
  before the thing has been measured.

## Testing strategy

- **Terminal core, exists today:** unit tests on the emulator and on key
  encoding, and tests that spawn a real program in a pseudo-terminal and
  assert on the resulting grid. No window is involved, so they run anywhere,
  including in the Nix build sandbox and in CI.
- **Protocol, host, daemon and client library, exist today:** each crate is
  tested through its public interface, with real programs in real
  pseudo-terminals. The daemon's tests start a daemon inside the test process
  and speak the protocol to it; they stop it and start another one to check
  that sessions come back with the same screen.
- **Command line, exists today:** end-to-end tests that run the real `gypaete`
  program: a daemon and hosts as separate processes, the daemon killed
  outright, and `gypaete attach` running in a pseudo-terminal whose screen the
  test reads.
- **Desktop window, exists today:** tests that run real programs in a real
  GPUI window rendered off screen, on a daemon started inside the test
  process. They press keys and check both the grid and the pixels of the
  rendered image. They need a graphics adapter and fonts, which the build
  sandbox does not have, so `nix flake check` and CI skip them; they are run
  by hand.
- **Agents, planned:** integration tests against a fake agent, a small
  scripted program that draws a known interface and fires hooks, so tests
  need neither a real agent, nor a subscription, nor the network.
- **UI:** kept thin so that little logic is only testable through a window.

Tests wait for what they expect to appear, with a deadline, rather than for a
fixed time. That is the one place where the code base polls: a test has
nothing to be woken by.

## Known gaps

What milestone 1 leaves out, short of what a terminal user would expect:

- `gypaete attach` cannot scroll the history of a session, and the wheel there
  does whatever the outer terminal does with it. The desktop application
  scrolls.
- The clients attached to a session share one scroll position: one that
  scrolls moves the others. Each client is to get its own. The protocol
  already allows it and the work is in the session host
  ([ADR-0015](adr/0015-clients-pull-grid-updates.md)).
- No selection of text with the mouse, in either client.
- Programs are not told when the window gains or loses focus.
- The daemon's log file is never trimmed.
- A session started from the desktop application gets that application's
  environment. Packaged with Nix, it includes the `LD_LIBRARY_PATH` the
  package sets for GPUI.
- Nothing stops the daemon when its last session is closed: it stays, idle.
  There is no command to stop it either; ending its process does, and leaves
  the sessions running.

## Platforms

Linux and NixOS first, then macOS, then native Windows. GPUI on Linux needs a
graphics driver with a compatible Vulkan or OpenGL adapter and loads some
libraries at run time; the flake is responsible for providing them, both in the
development shell and in the packaged application.

What has been exercised so far is NixOS under Wayland, with a Vulkan adapter.
The X11 backend is compiled in but has not been tried, and nothing has been
built on another operating system.

Platform-specific code (pseudo-terminal details, local socket, service
integration) is kept behind small modules so that the ports of milestone 7 do
not require restructuring.
