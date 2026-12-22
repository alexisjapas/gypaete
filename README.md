# Gypaete

A native, open-source cockpit for running and supervising a handful of coding
agents in parallel, each in its own git worktree, from the desktop or from a
phone. Written in Rust, with NixOS as a first-class platform.

> **Status: pre-alpha, milestone 0.** Today the repository contains a
> prototype: a single GPUI window that runs a command, for example a coding
> agent, in an embedded terminal. Everything else on this page is planned, not
> implemented. The [roadmap](docs/roadmap.md) says what comes when.

The name comes from *gypaète barbu*, the French name of the bearded vulture.

## What it is meant to be

An ADE (agentic development environment): not an editor, but the place from
which you launch coding agents, watch what each one is doing, unblock them,
review their diffs and merge their work.

- **Multi-agent.** Claude Code first, then Codex, then Gemini CLI and OpenCode.
  Agents run as their own native CLIs inside a real terminal, so anything that
  runs in a terminal can run in Gypaete.
- **A few agents on long tasks.** The design goal is that you always know what
  each agent is doing and which one is waiting for you, not that you can start
  fifty of them.
- **One worktree per task.** Each task gets its own git worktree and branch, so
  agents never edit the same files.
- **Sessions that survive.** A daemon owns the agents. Closing the window,
  crashing the UI or upgrading the daemon does not kill a running agent.
- **Reachable from a phone, without an account.** An Android client pairs with
  the daemon by QR code and connects peer to peer, end-to-end encrypted.
- **Agents that confer.** Ask two existing sessions to reach an agreement and
  write a consolidated summary, with hard limits so they cannot loop.
- **Native and light.** GPU-rendered UI, no web engine, event-driven all the
  way down.

## Why another one

[Orca](https://github.com/stablyai/orca) is the main inspiration for the
workflow, and [Zed](https://zed.dev) for the feel. Gypaete differs on four
points: native rendering, first-class Nix packaging, phone access without an
account, and mediated conversations between existing agent sessions. [docs/product.md](docs/product.md) gives the full positioning,
including the closest existing project, OxiMux.

## Planned features

| Feature | Milestone | Status |
|---|---|---|
| Cargo workspace, Nix flake, CI, GPUI terminal prototype | 0 | Done |
| Daemon, session host processes, attach and detach, CLI | 1 | Planned |
| Worktrees, setup scripts, agent status, dashboard, notifications | 2 | Planned |
| Diff review, line comments sent back to the agent, commit and push | 3 | Planned |
| Remote access over iroh, QR pairing, Android client | 4 | Planned |
| Rooms: mediated conversations between agents | 5 | Planned |
| GitHub pull requests and CI status | 6 | Planned |
| macOS, push notifications, Windows, structured (ACP) mode, minimal editor, plugins | 7 | Planned |

## Try the prototype

The development environment is a Nix flake. It provides the pinned Rust
toolchain and the native libraries GPUI needs. A setup without Nix is not
documented yet.

```sh
nix develop path:.                       # or: direnv allow

cargo run -p gypaete-desktop             # a window running your shell
cargo run -p gypaete-desktop -- claude   # a window running the given command
```

Without entering the shell:

```sh
nix run path:.            # build and run the desktop app
nix flake check path:.    # formatting, clippy, tests, licenses, package build
```

Without cloning the repository:

```sh
nix run "https://github.com/alexisjapas/gypaete/archive/refs/heads/main.tar.gz"
```

The `path:.` and the long URL are not optional for now: this repository uses
git's SHA-256 object format, which released versions of Nix cannot read. The
usual `nix run github:alexisjapas/gypaete` only works with Nix 2.37, which is
not released yet. [CONTRIBUTING.md](CONTRIBUTING.md#why-path) explains what
that changes.

What the prototype does and does not do:

- It runs one program in one terminal, at the size of the window, and closes
  when the program exits.
- Covered by automated tests that drive a real window off screen: colors and
  text styles, wide and combining characters, box drawing, typing, control
  keys, scrollback with the wheel and with Shift+PageUp and Shift+PageDown,
  paste with Ctrl+Shift+V, copies requested by the program (OSC 52), and the
  mouse events a program asks for: wheel, clicks and drags. Holding Shift
  keeps the wheel for the terminal's own scrollback.
- Not there yet: selecting text with the mouse in the terminal itself,
  telling a program when the window gains or loses focus, showing text while
  an input method composes it, the kitty keyboard protocol, settings. The
  font is the first installed one from a built-in list; `GYPAETE_FONT`
  chooses another.
- `--metrics` prints timing and memory statistics at exit, and
  `--bench-typing` types by itself to measure input latency. The results and
  the budgets derived from them are in
  [docs/performance.md](docs/performance.md).

It has been exercised on NixOS under Wayland only: by tests and benchmarks,
and by one working session of Claude Code so far. The X11 backend is compiled
in but has not been tried.

## Repository layout

```
crates/
  gypaete-term/      terminal core: PTY + emulation, no UI dependency
  gypaete-desktop/   GPUI application (binary: gypaete-desktop)
docs/
  product.md         vision, positioning, scope, glossary
  architecture.md    how the system is put together, and why
  roadmap.md         milestones and exit criteria
  performance.md     measurements and budgets
  adr/               architecture decision records
```

The crates planned for later milestones are listed in
[docs/architecture.md](docs/architecture.md#crate-layout).

## Documentation

- [Product](docs/product.md): the need, the positioning, what is in and out of
  scope.
- [Architecture](docs/architecture.md): processes, protocol, sessions, agent
  status, worktrees, rooms, security.
- [Roadmap](docs/roadmap.md): milestones 0 to 7 with their exit criteria.
- [Performance](docs/performance.md): what was measured on the prototype, and
  the budgets later work has to respect.
- [Architecture decision records](docs/adr/README.md): one short document per
  structuring decision, with the alternatives that were rejected.
- [Contributing](CONTRIBUTING.md): setup, commands, conventions.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
