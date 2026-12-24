# Gypaete

A native, open-source cockpit for running and supervising a handful of coding
agents in parallel, each in its own git worktree, from the desktop or from a
phone. Written in Rust, with NixOS as a first-class platform.

> **Status: pre-alpha, milestone 2 in progress.** Today Gypaete runs
> programs, for example coding agents, in terminal sessions that belong to a
> background daemon: a desktop window and a command-line client show them,
> and closing either one stops nothing. For Claude Code and Codex it also
> shows whether the agent is working, waiting for you or done. It starts a
> task in a git worktree of its own, on its own branch.
> It shows nothing of git beyond that: no status, no diff. Everything else
> on this page is planned, not implemented. The [roadmap](docs/roadmap.md)
> says what comes when.

> *Last to the carcass, first to the marrow.*

Gypaete (say "zhee-pah-ett") is named after the *gypaète barbu*, the French
name of the bearded vulture. It rarely hunts: it comes after the others, drops
the bones they leave onto rocks, and eats the marrow. That is the place this
project wants for you: agents do the work, and what reaches you is the marrow,
the few decisions that are yours to take. The bird also colours its feathers
with iron oxide, which is to say rust.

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
- **Native and light.** GPU-rendered UI, no web engine, event-driven all the
  way down.

## Why another one

[Orca](https://github.com/stablyai/orca) is the main inspiration for the
workflow, and [Zed](https://zed.dev) for the feel. Gypaete differs on three
points: native rendering, first-class Nix packaging, and phone access without
an account. [docs/product.md](docs/product.md) gives the full positioning,
including the closest existing project, OxiMux.

## Planned features

| Feature | Milestone | Status |
|---|---|---|
| Cargo workspace, Nix flake, CI, GPUI terminal prototype | 0 | Done |
| Daemon, session host processes, attach and detach, CLI | 1 | Implemented, not proven in daily work yet |
| Agent status for Claude Code, shown in the window and in the list of sessions, with desktop notifications | 2 | Implemented, tried in one short session |
| Repositories, a worktree and a branch per task, setup scripts; tasks started from the window | 2 | Implemented, tried on a throwaway repository |
| Adding a repository, finding one that was moved, opening and removing a worktree from the window | 2 | Implemented, tried in tests only |
| The window arranged by working tree, with tabs in each (agents and terminals), dragged beside or above one another; a worktree made under a name that is proposed; agents found on the machine and chosen in the window | 2 | Implemented, tried in tests only, with stand-ins for the agents |
| Replacing the daemon without ending a session; a client says when the daemon is another build, when its own build was replaced, and which sessions run in a host of another build | 2 | Implemented, tried from the command line |
| Sessions that come back after everything was stopped, or after a restart of the machine: listed as stopped, and started again by a click, with what their terminals showed | 2 | Implemented, tried without a real restart of the machine and with a stand-in for the agent |
| Codex as a second agent: its status, and its conversation taken up again | 2 | Implemented, tried with the real Codex against a stand-in for its model |
| An agent says that its worktree is ready to be merged, checked against git and shown in the window and in the list of worktrees | 3 | Implemented; Claude Code did its part in one try, on a throwaway repository |
| Merging a worktree that is ready from the window, once what its agent said was read, and removing it with its tabs | 3 | Implemented, tried in tests only |
| Several worktrees that are ready, merged one after the other | 3 | Planned |
| Several worktrees that go together, tested as one with `.gypaete/check` and merged at once; an agent repairs when the tests fail | 3 | Implemented for Claude Code, tried in tests only |
| A request that is off topic handed over to the agent that is on its subject, or proposed as a session in its worktree or in a new one | 3 | Implemented; Claude Code did its part in a few tries, on a throwaway repository |
| What agents ask, the documents to accept and the points to follow, in one panel by project, kept on disk; the answers given to the agent as a message | 3 | Implemented for Claude Code, tried in tests; the real one asked, and went on with the answer, in a few tries on a throwaway repository |
| A word in the window when a second agent is opened in a folder where one runs | 3 | Implemented, tried in tests only |
| The changes of a worktree, file by file, opened before it is merged | 3 | Implemented, tried in tests only |
| Comments on the lines of these changes, sent to an agent of the worktree at once | 3 | Implemented for Claude Code, tried in tests; the real one took such a message whole |
| Push, pull and fetch from the window, and how far a branch is from its remote | 3 | Implemented, tried in tests only |
| Commit from the window | 3 | Planned |
| Remote access over iroh, QR pairing, Android client | 4 | Planned |
| GitHub pull requests and CI status | 6 | Planned |
| macOS, push notifications, Windows, structured (ACP) mode, minimal editor, plugins | 7 | Planned |

## Try it

The development environment is a Nix flake. It provides the pinned Rust
toolchain and the native libraries GPUI needs. A setup without Nix is not
documented yet.

```sh
nix develop path:.                       # or: direnv allow

run-desktop              # the window on your sessions, or on your shell in a first one
run-desktop claude       # the window, with the given command in a new session

run-gypaete list         # the sessions, from any terminal
run-gypaete attach 1     # session 1 in this terminal; Ctrl+\ detaches
run-gypaete --help       # the other commands
```

`run-desktop` and `run-gypaete` are commands of the development shell: they
build the code of the checkout with cargo, then run it.

Without entering the shell, built as a Nix package:

```sh
nix run path:.                     # the window
nix run path:.#gypaete -- list     # the command-line client
nix flake check path:.             # formatting, clippy, tests, licenses, package build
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

What it does and does not do:

- Sessions belong to a daemon that the first client starts and that keeps
  running afterwards. Closing the window ends no session: the next window
  lists them all. Each session has a process of its own that holds its
  terminal, so a session also survives the daemon being stopped or killed,
  and comes back with the exact screen it had. `gypaete daemon restart`
  replaces the daemon by the one of the program that is installed now, as
  after an upgrade; the window and `gypaete list` say when the daemon is
  another build than they are, and which sessions still run in a host of
  another build than the daemon.
- The window starts an icon in the notification area of the desktop, which
  stays when the window is closed: the eye of a bearded vulture, open while
  the daemon runs and closed when nothing does. Its red globe grows with
  the number of agents that work, and is largest when one waits for you. It
  blinks once in a while, unless the animations are off in the settings. A
  click makes it blink and opens its menu, which opens the
  window, on a session that waits when one does, or hides the one that is
  open (it closes, and the next one opens as it was left), restarts Gypaete as the
  build that is installed (the daemon, the icon and the windows; the
  sessions keep running), and stops everything: the sessions are then
  stopped, and kept. `--no-tray` opens the window without it. It needs a desktop with a notification area that
  speaks StatusNotifierItem; it is tested on a session bus of its own, and
  was seen in one panel only, that of COSMIC, before its last changes.
- The window lists working trees: "Terminals" for what is in no repository,
  then each repository with its main working tree and, drawn under it as a
  tree, its worktrees. The sessions of the one that is chosen are tabs
  above the terminal, as many agents and shells as you open there.
  Ctrl+Shift+T opens a terminal tab, Ctrl+Shift+W closes the one shown,
  Ctrl+Tab and Ctrl+Shift+Tab go from one tab to the next, and
  Ctrl+Shift+PageDown and Ctrl+Shift+PageUp from one working tree to the
  next. `exit` in a terminal closes its tab. Any other session whose
  program ended stays, with its last screen, until it is closed. Closing one
  whose program still runs is asked first. Drag the edge of the list to give
  it another width, and double-click it to fit the list to its words, or to
  give it back its standard width. A click on the eye folds the list to the
  names of the repositories, written upwards, and unfolds it.
- The `+` of a repository makes a worktree on a new branch and starts your
  preferred agent in it. It asks for a name, and proposes one, such as
  `tarn`: Enter takes it, and typing replaces it. "Rename branch" in the
  menu of its line gives it another one later. "Settings" shows which of
  Claude Code, Codex, OpenCode and Mistral Vibe are installed, and lets you
  choose those the `+` above the tabs offers and the one you prefer. Claude
  Code and Codex show their status; the two others are started as plain
  programs, and were not tried.
- Several tabs of a working tree share the screen: drag a tab onto a
  terminal, near an edge to put it on that side, in the middle to put it in
  its place. The tab that is shown can be dragged to a side of its own
  terminal: the one you looked at before it takes the rest. Drag what is
  between two terminals to give one more room, and
  double-click it to make them even again. "Show alone" in the menu of a tab
  goes back to one. The next window opens with it.
- Sessions come back after everything was stopped, and after a restart of
  the machine: they are listed as stopped, and nothing runs in them. A
  click on one starts it again, as does `gypaete attach`, in a terminal
  that shows what it showed, history and colours included. A session
  started as `claude` goes on with its conversation (`claude --resume`), a
  shell is a new shell in the same directory, and any other program waits
  for Enter before it runs again. What ran inside a shell does not come
  back, a `claude` you typed there included, and a terminal is only kept
  when its session ends in order: not after a power cut. Closing a session
  forgets it. It was tried with the processes told to terminate as a
  machine that shuts down tells them, not with a real restart, and with a
  stand-in for Claude Code, not with the real one.
- `gypaete` does the same from a terminal: `list`, `new`, `attach` and
  `close`. Two clients can show the same session at once, and each scrolls
  back through its history without moving the other.
- A session whose program is `claude` or `codex` shows what the agent is
  doing: idle, working, waiting, asking you something, or "turn over", with what it
  waits for or the first line of its last answer. In the list, a gold eye marks all
  that waits for you, and a check only what was said to be ready to merge.
  A desktop notification comes when an agent starts waiting, asks you
  something or finishes, unless you are looking at it, also while the window
  is closed. A click on it opens the session, and it goes away once it is
  out of date. The icon sends them; without it the window does, while it is
  open. The agent is given its
  hooks on its command line for that; none of your files is modified. An
  agent you type yourself in a shell session is not followed.
  [docs/architecture.md](docs/architecture.md#status-from-hooks) says how it
  works and what it gets wrong.
- A task can have a worktree of its own. `gypaete repo add`, typed in a
  repository, makes it known. `gypaete new --worktree fix/scroll -- claude`
  then starts the program in the worktree of that branch: both are created
  if need be, under `~/.local/share/gypaete/worktrees`, and the same command
  typed again opens another terminal in the same worktree. A repository can
  have an executable `.gypaete/setup`: it runs in each new worktree, in the
  terminal of the session and before its program, to copy a `.env` or
  install dependencies. An executable `.gypaete/teardown` runs once a worktree
  was removed, to clear what is kept for it elsewhere, as a directory of
  builds. `gypaete worktree list` shows the worktrees with
  their sessions, and `gypaete worktree remove` deletes one, unless a
  session still runs in it or, without `--force`, it holds work that is not
  committed. Git 2.38 or later is needed. In the window, Ctrl+Shift+N asks
  for a branch and a command and starts the same task; quotes keep an
  argument with blanks together, as in
  `fix/wheel claude "the wheel scrolls the wrong way"`. Every worktree has
  its line in the list of the window. A right click opens a menu that
  closes a tab, removes a worktree with its tabs, once it has said whether
  its commits are in the branch of the main working tree, or forgets a repository. A
  repository whose folder was moved says so, and asks where it is now.
  [docs/architecture.md](docs/architecture.md#worktrees) has the details.
- An agent says that its worktree is ready to be merged with
  `gypaete ready "what was done"`. It is refused while something is not
  committed or while the branch of the main working tree has commits the
  worktree does not have. The line of the worktree then says so, until one of
  the two branches moves; the menu of the line does the same by hand. Claude
  Code and Codex are told of it when they start in a worktree; what your
  `AGENTS.md` or `CLAUDE.md` says about committing and merging comes first.
- When you ask an agent for something that has nothing to do with its work, it
  passes it on with `gypaete propose` instead of mixing the two. If an agent
  is on that subject already, in another worktree, it is given your request
  once it is at rest: both worktrees show it above the terminal, and you can
  withdraw it until then. If a worktree is on that subject and has no agent,
  starting one there is proposed to you, and otherwise in a new worktree, made
  from what the main working tree has checked out. You see the message the new
  agent would get, and nothing starts until you click "Start". Claude Code and
  Codex are told of it when they start in a repository Gypaete knows; only
  Claude Code can be handed a request.
- An agent that needs a decision of yours asks with `gypaete ask`, and ends
  its turn. "Questions", beside "Changes" or with Ctrl+Shift+Q, lists what
  waits for you in the project: what is asked, with its context, choices and
  what the agent recommends, documents to accept, and the points you want to
  follow. Your answer is given to the agent as a message once it is at rest,
  and you can take it back until then. The daemon writes all of it to disk: a
  question outlives its conversation, its worktree and the daemon. Only Claude
  Code is told of the command, and only it can be given an answer: for
  another agent, you copy it.
- You merge, from the window. "Review" on the line leads to what the agent said
  last. "Merge" takes its place once that was on your screen: one answer
  brings the branch of the main working tree forward, on your machine only,
  and removes the worktree with its tabs, and its branch unless you untick
  that.
- The window has a light theme and a dark one: the sun or the moon under the
  list changes it, for the terminals too, and the next window opens with it.
- "Settings" under the list chooses the title and the buttons of the window:
  those of the desktop, those of Gypaete at the end of the tabs, or none. It
  also stops what moves, and the fetch of the remotes every five minutes. The next window opens as the last one was left: its
  size, the tab it showed, and the tabs that shared the screen.
- An agent has the environment of its project, in the main working tree as in
  every worktree, when an `.envrc` makes it and `direnv` is installed. An
  `.envrc` you allowed in the main working tree is allowed in its worktrees
  while it is the same. When that file or the flake changes, the next command
  of a Claude Code that runs has the new environment.
- Covered by automated tests: the daemon killed under running sessions, with
  real processes; and, driving a real window off screen: colors and
  text styles, wide and combining characters, box drawing, typing, control
  keys, scrollback with the wheel and with Shift+PageUp and Shift+PageDown,
  paste with Ctrl+Shift+V, copies requested by the program (OSC 52), the
  mouse events a program asks for: wheel, clicks and drags, and the focus
  gained and lost, for a program that asks to be told. Holding Shift keeps
  the wheel for the terminal's own scrollback.
- Text is selected with the mouse in the terminal: a drag, a double click
  for a word, a triple click for a line. A drag past the top or the bottom
  scrolls and goes on selecting, the wheel scrolls without losing what is
  selected, and Shift with a click extends it to there. Releasing the button
  makes it the primary selection, which a middle click pastes, and
  Ctrl+Shift+C copies it to the clipboard, with what the screen does not
  show. Under a program that asked for the mouse, holding Shift selects.
  Covered by the same tests.
- Not there yet: showing text while an input method composes it, the kitty
  keyboard protocol, settings. The font of terminals is the first installed
  one from a built-in list; `GYPAETE_FONT` chooses another.
- Not there yet either: scrolling back in `gypaete attach`, and the rest of
  [the known gaps](docs/architecture.md#known-gaps).
- `--metrics` prints timing and memory statistics at exit, and
  `--bench-typing` types by itself to measure input latency. The results and
  the budgets derived from them are in
  [docs/performance.md](docs/performance.md).

It has been exercised on NixOS under Wayland only, by tests and benchmarks.
The milestone 0 prototype ran one working session of Claude Code; nobody has
worked in the daemon-based version yet. The status of agents was tried with
Claude Code 2.1.347 in one short session, with Codex 0.177.4 against a
stand-in for its model, and worktrees on a throwaway repository. The X11 backend is compiled in but has not been tried.

## Repository layout

```
crates/
  gypaete-term/      terminal core: PTY + emulation, no UI dependency
  gypaete-proto/     protocol between clients, daemon and session hosts
  gypaete-host/      session host: one process per session, holds its terminal
  gypaete-daemon/    daemon: the registry of sessions, repositories and worktrees
  gypaete-agents/    what is specific to each agent: starting it, reading its hooks
  gypaete-git/       the git program behind a trait, for worktrees so far
  gypaete-client/    client library shared by every client
  gypaete-cli/       command-line client, daemon and host (binary: gypaete)
  gypaete-desktop/   GPUI application (binary: gypaete-desktop)
  gypaete-marble/    the marble of the window, computed as pixels
  gypaete-eye/       the eye of the window and of the icon, and how it blinks
  gypaete-tray/      icon of the notification area (binary: gypaete-tray)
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
  status, worktrees, security.
- [Roadmap](docs/roadmap.md): the milestones, 0 to 7, with their exit
  criteria.
- [Backlog](docs/backlog.md): small things that are wanted, thought through
  and put off.
- [Ideas for later](docs/ideas.md): what is not planned, and kept so that it
  is not lost.
- [Performance](docs/performance.md): what was measured, and the budgets
  later work has to respect.
- [Architecture decision records](docs/adr/README.md): one short document per
  structuring decision, with the alternatives that were rejected.
- [Contributing](CONTRIBUTING.md): setup, commands, conventions.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

The fonts of the window, Alegreya Sans and Marcellus, are under the SIL Open
Font License 1.1: see
[crates/gypaete-desktop/fonts](crates/gypaete-desktop/fonts).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
