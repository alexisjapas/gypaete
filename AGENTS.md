# Instructions for coding agents

Gypaete is a native cockpit, written in Rust, for supervising coding agents
that run in parallel in git worktrees. Status: pre-alpha, milestone 3 in
progress.

## Read first

- [docs/architecture.md](docs/architecture.md) for how the system is put
  together. It marks what exists today and what is only planned.
- [docs/adr/](docs/adr/README.md) for the decisions already taken and the
  alternatives already rejected, which `scripts/adr-index` lists. Do not
  re-open one without new information.
- [docs/roadmap.md](docs/roadmap.md) for what the current milestone covers.
  Do not build features from later milestones unless asked, and nothing from
  [docs/ideas.md](docs/ideas.md): what is there is not planned.
  [docs/backlog.md](docs/backlog.md) has the small things that are wanted
  later: start one only when asked, and take it out once it is done.
- [docs/performance.md](docs/performance.md) for the performance budgets. A
  change that crosses one needs a fix or a recorded decision.

## Environment and commands

Everything runs inside the Nix development shell (`nix develop path:.`, or
direnv). `cargo` is not on the PATH outside it. Every Nix command takes
`path:.`: the repository uses git's SHA-256 object format, which Nix cannot
read (see CONTRIBUTING.md).

- `run-desktop` builds the checkout and opens the window on the sessions that
  exist, or on a shell in a first one; `run-desktop <command>` starts that
  command in a new session. `run-gypaete <arguments>` builds and runs the
  `gypaete` program, which is the command-line client, the daemon and the
  session hosts. Both are commands of the development shell. With plain
  cargo, `cargo build --workspace` comes first: the window needs `gypaete`
  and `gypaete-tray` next to it.
- The window starts `gypaete-tray`, the icon of the notification area, on
  the desktop of the user. Give `--no-tray` to every window you open, so
  that no icon of yours appears there. To try the icon itself, give it a
  session bus of your own, as its tests do: never the one of the user.
- Sessions and the daemon outlive the program that started them. To try
  something, set `GYPAETE_RUNTIME_DIR` to a directory of your own, so that
  you get a daemon of your own. When you are done, close its sessions, which
  outlive it, and stop it with `gypaete daemon stop` and the same variable
  set. Never stop the daemon of the user's own sessions. Set
  `GYPAETE_DATA_DIR` to another directory of your own too: it is where the
  list of repositories and the choice of agents are kept, where worktrees
  are created and where sessions are kept to be started again, and without
  it your experiments share those of the user. A session whose host ended is
  not gone: it is
  listed as stopped until it is closed.
- A build does not replace the daemon that runs: it is still the build
  before, and may not know what the new clients ask. `run-gypaete daemon
  restart` replaces it by the one of the checkout, and the sessions keep
  running.
- The tests of worktrees run the real `git`, which the development shell
  provides.
- While you work, run what the change can break: `cargo test --workspace
  <part of a test name>`, and `cargo clippy --workspace --all-targets`. Keep
  `--workspace` even for one crate: with `-p`, cargo picks other features for
  some dependencies and compiles them again.
- `cargo test --workspace` runs the tests that need no display. Those of
  the icon start a `dbus-daemon` of their own, which the development shell
  provides.
  `cargo test --workspace -- --ignored` runs the window tests, which
  need a graphics adapter and fonts: run them while you work on the desktop
  crate. `nix flake check` runs them too, on a software renderer.
- `nix flake check path:.` runs formatting, clippy, tests, cargo-deny and the
  package build. It is what CI runs. Run it before declaring a task finished:
  CI does not run on pushes to `main`, so between two tags it is the only
  check there is.
  Once is enough: after the last change, with `main` merged, not after each
  step. It compiles our crates again from nothing, the release package
  included, on every core. If it fails, fix the cause with the cargo command
  that shows it, then run the check again.
- Build output goes to `$CARGO_TARGET_DIR`, outside the repository, which the
  shell sets to a directory of its own for each worktree. Never
  build into the tree: `path:.` copies the whole directory to the Nix store.
- With `path:.`, Nix sees untracked files too. `git add` a new file anyway, or
  it will be missing in CI.

## Rules

- `gypaete-term` must not depend on any UI crate. `gypaete-desktop` stays thin:
  rendering and input only.
- No polling loops or periodic timers to observe state. Use events.
- Wrap hard-to-replace dependencies (terminal emulation, PTY, UI toolkit, git,
  transport) behind project types.
- Never copy code from Zed's application crates: they are GPL-licensed. GPUI
  itself is Apache-2.0 and is the only part of that code base we may depend on.
- Few decisions need an ADR in `docs/adr/`: those that are expensive to
  reverse and are about security or privacy, a protocol or a data format, how
  the processes are put together, or a dependency that is hard to replace.
  When in doubt, write none. How the window looks and behaves needs none:
  `docs/guide.md` says what it does, and the commit message says why.
- A decision of that kind that contradicts an accepted ADR needs a new ADR
  that supersedes it. When what is replaced would need none today, write no
  new one: mark the old one `Deprecated`, with the date and what replaced it
  in a few words.
- It is the owner who accepts an ADR: leave it `Proposed`, commit it, and
  submit it with `gypaete ask --read <file>`. The context says in a few plain
  lines what it changes for them, what you recommend and what happens if they
  refuse, so that they can decide without reading the document. Without that
  command, put the same in your answer.
- The details of how the window looks and behaves are yours to decide, in
  keeping with what is there. The owner chooses, on a drawing or in a sentence,
  a whole new screen, a change of the overall look, and a behavior nobody asked
  for.
- Do not state a measurement, a compatibility claim or a feature in the docs
  unless it exists and you verified it. Mark planned things as planned.
- `README.md` is the first screen for someone who does not know Gypaete: keep it
  short. What a feature does goes in `docs/guide.md`, how far it was tried in
  `docs/status.md`. Its pictures are made by `scripts/readme-images`, never from
  real sessions.
- What is worked on is in [.gypaete/topics](.gypaete/topics), one small file for
  each topic. Work on one of them ticks its steps and moves its stage in the same
  commits, with `gypaete topic`, and only for what is really done. Nothing private goes there: no name of a person or of a computer, no
  path of a home directory.
- Code, comments, commit messages and documentation are in English.
- Commit messages follow Conventional Commits, scoped by crate name without the
  `gypaete-` prefix, for example `feat(term): ...`.
- CI runs when a tag is pushed, not on every push to `main`. A tag marks a
  finished roadmap milestone, an intermediate state that matters, or a request
  from the owner: do not create one for anything else. Naming is in
  CONTRIBUTING.md.
- The version in `Cargo.toml` changes only on `main`, when the owner makes a
  version.
