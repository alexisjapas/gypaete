# Product

This document says what Gypaete is for, who it is for, how it differs from what
already exists, and what it deliberately leaves out. How it is built is in
[architecture.md](architecture.md); when is in [roadmap.md](roadmap.md).

## Vision

A native cockpit from which one developer runs a handful of coding agents in
parallel on long tasks, each in its own git worktree, and can always answer
three questions at a glance: what is each agent doing, which one needs me, and
what did they change. The same cockpit is reachable from a phone, without an
account and without a service operated by the project.

It is also where that developer follows whole projects, not only the agents
that run now. For each project: what it is working on, how far each of these
topics is, whether it is a try to throw away or meant to last, and which agents
and branches are on it. What lasts of this is in the repository of the project,
in plain files that agents keep up to date; what is live comes from the
daemons. The owner extended the vision to this on 2026-12-31; the
[roadmap](roadmap.md#next-in-this-order) says what of it exists.

In one line, as the project owner put it: something like Orca, extremely fast,
on NixOS.

## The need

Coding agents such as Claude Code, Codex, Gemini CLI and OpenCode are terminal
programs. Running several of them at once on the same repository raises
problems the agents themselves do not solve:

- **Isolation.** Two agents editing one checkout step on each other.
- **Attention.** With several long-running agents, the scarce resource is the
  human. An agent that waits twenty minutes for a permission prompt nobody saw
  wastes more time than a slow model.
- **Continuity.** A task that runs for hours must not depend on a window
  staying open, on a laptop staying awake in front of you, or on the tool not
  being upgraded in the meantime.
- **Review.** Agents produce diffs. The human needs to read them, comment on
  precise lines, and send that feedback back.
- **Reach.** When an agent blocks while you are away from the desk, a phone
  should be enough to unblock it.
- **Continuation.** A project outlives its tasks. Once a branch is merged,
  nothing says what it was a step of, what is left, or which project
  a developer put aside, and where.
- **Coordination.** After discussing a problem separately with two agents, you
  sometimes want them to settle their differences and hand you one answer.

Tools exist for most of these. The need here is for one that is native, light
on memory and CPU, comfortable on NixOS, and that does not require an account.

## Target user and usage

One developer, on their own machines: a workstation, possibly a VPS.

- **A handful of agents**, not a fleet. The design budget goes to making each
  agent's progress easy to follow, not to scaling the count.
- **Mostly very long, autonomous tasks**, with interactive pair-programming
  sessions as the secondary case.
- **Existing subscriptions or API keys.** Gypaete drives the vendors' official
  CLIs, so whatever authentication those CLIs accept keeps working.
- **GitHub** as the forge during the experimental phase.

Later, friends of that developer who are not technical should be able to use it
for projects of their own: what it shows is in plain words, and nothing asks
them to read code or to learn a method.

Teams, shared servers and multi-user access control are not a target for v1.

## Positioning

The statements about other projects below come from their own READMEs and
documentation as read in December 2026. They may have changed since.

### Orca

[Orca](https://github.com/stablyai/orca) is the reference for the workflow: an
open-source (MIT) ADE that runs CLI agents side by side, each in its own git
worktree. According to its README and docs:

- It appears to be an Electron application (its repository contains an
  electron-vite configuration), and its documentation describes its terminal as
  xterm.js-based.
- On Linux it is distributed as an AppImage and through AUR packages. No Nix
  package is mentioned.
- Its mobile companion (iOS and Android, in beta) connects either through a
  hosted relay, which requires signing in, or directly over LAN or Tailscale.
- Agent status (working, waiting, done) comes from hooks that Orca manages.
- Orchestration means a coordinator agent that starts worker agents through the
  Orca CLI.
- It covers a lot more ground: bots triggered from Slack, Linear or GitHub,
  cloud VMs per worktree, an embedded browser with a design mode, computer use,
  automations. It dictates too, which Gypaete takes on since 2026-12-26
  ([ADR-0069](adr/0069-gypaete-writes-what-is-said-to-the-window.md)).

Gypaete takes the core workflow and differs on four points:

1. **Native rendering.** A GPU-rendered UI with no web engine, for low input
   latency and a small memory and CPU footprint.
2. **NixOS first.** A flake with a development shell and a package is part of
   the project today, and none of it is a community afterthought. A module to
   run the daemon as a service is an [idea for later](ideas.md), not a plan.
3. **Phone access without an account.** Pairing by QR code and a peer-to-peer,
   end-to-end encrypted link. Nothing to sign in to.
4. **Concertation between existing sessions.** Agents can already spawn
   sub-agents on their own. What is missing is the ability to take two sessions
   that already have context and have them converge, under hard limits.

### Zed

[Zed](https://zed.dev) is the reference for the feel: a GPU-rendered,
keyboard-first editor where nothing lags. Gypaete uses GPUI, the UI framework
Zed is built on. Zed also has agent features of its own. The difference is one
of scope: Zed is a code editor that hosts agents; Gypaete is a cockpit for
agents that leaves editing to whatever editor you already use.

### OxiMux

[OxiMux](https://github.com/nhtera/OxiMux) is the closest existing project.
Its README describes "a Rust-native, multi-agent development cockpit for macOS
and Windows", built on GPUI, `alacritty_terminal`, `portable-pty`, SQLite and
Tokio, with an out-of-process PTY relay daemon that survives relaunch and phone
pairing over iroh. That is nearly the technical stack chosen here, which is
good evidence that the stack works.

According to the same README, it targets macOS and Windows only, its phone
client is built with React Native, and it does not mention messaging between
agents. Gypaete targets Linux and NixOS first, and a native Android client.
Contributing Linux support to OxiMux instead of starting a new project was a
real alternative; a separate project was chosen because it is also meant as a
place to practice building such a system from the ground up.
OxiMux remains a useful reference to read (it is Apache-2.0).

### Other prior art

- [hcom](https://github.com/aannoo/hcom) connects independent coding agents
  through hooks and a local database so they can message each other. Its README
  does not describe a mechanism that bounds a conversation. Gypaete plans
  nothing of the kind for now: conversations between agents are among the
  [ideas for later](ideas.md), where bounding them is the point.

## Scope of v1

"v1" means milestones 0 to 6 of the [roadmap](roadmap.md).

- A daemon per machine that owns agent sessions; a desktop client that can
  connect to several daemons; a CLI.
- Agents run as their native CLIs in a pseudo-terminal: Claude Code and Codex
  first.
- Sessions survive closing the UI and restarting or upgrading the daemon.
- One worktree per task, with a per-repository setup script.
- Agent status (working, waiting, done) on a dashboard, with desktop
  notifications.
- Diff review per worktree, line comments sent back to the agent, commit and
  push.
- An Android client for supervision: status, the agent's terminal, sending a
  prompt, answering a permission request. Paired by QR code.
- The page of a project, its topics with their stages, and a home for all the
  projects.
- GitHub: pull requests, CI status, sending failures back to an agent.
- Linux, with Nix packaging.

## Non-goals

Stated so that scope does not creep. Some may be revisited after v1; the
roadmap's last milestone lists the ones already expected.

- **A code editor.** No LSP, no multi-file editing. A minimal editor for small
  touch-ups may come later; a full one will not.
- **Fleets.** Dozens of agents, fan-out of one prompt to many, tournaments.
- **Bots and automations** triggered from Slack, Linear, issue trackers or
  schedules.
- **Cloud infrastructure**: provisioning VMs or sandboxes, a hosted relay,
  accounts.
- **Containers or VM isolation per task** in v1. Isolation is the worktree.
- **A plugin system** in v1. Internal boundaries are kept clean so one can be
  added; none is exposed.
- **Replacing the agents' own interfaces** in v1. A unified, structured chat
  view (through a protocol such as ACP) is planned after v1 as an additional
  mode.
- **Multi-user** access, roles, or sharing a daemon between people.
- **Full mobile parity.** The phone supervises; it does not replace the desk.

## Qualities, in priority order

1. **Stability.** A long task is never lost because of the tool.
2. **Responsiveness.** Low input latency, smooth rendering, small memory and
   CPU footprint. The budgets were set by measurement in milestone 0 and are
   in [performance.md](performance.md).
3. **Legibility.** The state of every agent is visible without digging.
4. **Portability.** Linux first, then macOS, then Windows; no Linux-only
   assumptions outside platform modules.
5. **Extensibility.** Later, and never at the expense of the first three.

## Glossary

- **ADE** (agentic development environment): a tool whose primary objects are
  coding agents and their work, as opposed to an IDE whose primary object is
  the source file.
- **Agent**: a coding assistant that runs as a CLI program, such as Claude
  Code, Codex, Gemini CLI or OpenCode.
- **Session**: one running agent (or shell) in its pseudo-terminal, tracked by
  the daemon. It has a status and belongs to a worktree.
- **PTY** (pseudo-terminal): the operating-system device that makes a program
  believe it is talking to a terminal. Gypaete runs each agent in one.
- **Topic**: something a project works on for a while, such as a feature or a
  study, with a stage, a theme, steps and the topics it needs. One small file of
  its repository. See
  [ADR-0066](adr/0066-each-topic-of-a-project-is-a-small-file-of-its-repository.md).
- **Worktree**: an additional working directory attached to the same git
  repository, on its own branch, sharing the repository's object store. See
  [ADR-0010](adr/0010-worktree-model.md).
- **Daemon** (`gypaete daemon`): the background process, one per machine, that
  owns sessions, worktrees and state, and that every client talks to.
- **Host process** (`gypaete host`): a process, one per session, that holds
  the pseudo-terminal and the state of its terminal, so that the agent keeps
  running when the daemon restarts.
- **Client**: a program that talks to a daemon: the desktop application, the
  Android application, the CLI.
- **Hook**: a command an agent runs at defined points of its life cycle (for
  example when it starts waiting for input). Gypaete uses hooks to learn an
  agent's status.
- **Pairing**: the one-time exchange, by QR code, that authorizes a phone to
  connect to a daemon.
