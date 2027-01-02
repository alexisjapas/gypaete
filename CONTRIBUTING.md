# Contributing to Gypaete

Gypaete is pre-alpha. The architecture is written down but most of it is not
built yet, so the most useful contributions right now are the ones that follow
the [roadmap](docs/roadmap.md). Read [docs/architecture.md](docs/architecture.md)
before changing anything structural.

## Development environment

The only supported setup today is the Nix flake at the repository root. It pins
the Rust toolchain and provides the native libraries GPUI links against or
loads at run time. Pinning everything in the flake means a build that works on
one machine works on another, and in CI.

```sh
nix develop path:.   # enter the development shell
# or, with direnv:
direnv allow         # the shell loads automatically when you cd into the repo
```

A setup without Nix is not documented yet. If you get one working, a pull
request documenting it is welcome.

### Why `path:.`

This repository uses git's SHA-256 object format. Nix reads git repositories
through libgit2 and cannot open this one: a plain `nix develop` fails with
`unknown object format 'sha256'` (checked with Nix 2.35 and 2.36).
Writing the flake reference as `path:.` makes Nix read the directory as plain
files instead. Every Nix command in this repository therefore takes `path:.`,
and `.envrc` does the same.

This is temporary. Support for SHA-256 repositories was merged into Nix's
development branch on 2026-12-19
([NixOS/nix#16997](https://github.com/NixOS/nix/pull/16997)), and a
development build of Nix 2.37 (`2.37pre20261220`) opens this repository with a
plain `nix develop`. `path:.` can go once a release that contains it is what
contributors and CI run. Why the repository stays in this format is recorded
in [ADR-0013](docs/adr/0013-sha-256-repository-format.md).

The same limit applies to fetching the repository from GitHub. With a released
Nix (2.35.6 was tried), `github:alexisjapas/gypaete` fails because the
revision is not a SHA-1 name; the development build of 2.37 accepts it. Until
then, the tarball URL given in the README does the job: built from it, the
package has the same store path as when built from a local checkout.

It has two consequences:

- Nix copies the whole directory, `.git` included, to its store each time
  something in it changed. Build output would make that copy huge, so the
  development shell sets `CARGO_TARGET_DIR` to a directory outside the tree:
  `~/.cache/gypaete/target`, and for a worktree one of its own in
  `~/.cache/gypaete/worktrees`, named after it, so that two can be built at
  once. The first build of a worktree takes the dependencies from a shared
  cache (see [What a build costs](#what-a-build-costs)), and still several
  gigabytes. Gypaete deletes that directory when it
  removes the worktree, by `.gypaete/teardown`; for a worktree you remove
  with git, do it by hand. A `CARGO_TARGET_DIR` you set elsewhere is kept,
  and is yours to delete. Do not build into the
  repository.
- A normal flake only sees the files git tracks. With `path:.` it sees every
  file in the directory, tracked or not. A file you forgot to `git add` works
  on your machine and is missing in CI.

## Everyday commands

Run these inside the development shell.

| Command | What it does |
|---|---|
| `run-desktop` | Builds the checkout and opens the window on your sessions, or on your shell in a first one |
| `run-desktop claude` | Same, with the given command in a new session |
| `run-gypaete list` | Builds and runs the command-line client; `--help` lists its commands |
| `cargo build --workspace` | Builds the three programs. `cargo run -p gypaete-desktop` alone builds neither `gypaete` nor `gypaete-tray`, which the window needs next to it; `run-desktop` does |
| `cargo test --workspace` | Runs the tests that need neither a display nor a graphics adapter |
| `cargo test --workspace -- --ignored` | Runs the window tests on your graphics adapter (see below) |
| `cargo fmt --all` | Formats the code |
| `cargo clippy --workspace --all-targets -- --deny warnings` | Lints, as CI does |
| `scripts/compatibility [<commit>]` | Whether the checkout works with the last tag, or with another commit (see [Versions](#versions)) |
| `cargo deny check` | Licenses, banned crates, sources and security advisories |
| `nixfmt flake.nix` | Formats the flake |
| `nix flake check path:.` | Formatting, clippy, all the tests, window tests included, licenses and the package build |
| `nix build path:.` / `nix run path:.` | Builds / runs the desktop app as a Nix package |
| `nix run path:.#gypaete -- list` | Runs the command-line client of that package |

Run `nix flake check path:.` before you push, and before opening a pull
request. CI runs the same command, plus `cargo deny check advisories`, which
needs the network and so cannot run inside a Nix build. A CI run takes about
eleven minutes, because nothing is cached between runs yet. It does not run
on every push: see [Tags and CI](#tags-and-ci).

`GYPAETE_LOG=info` (or `debug`, `trace`) makes the application print what GPUI
and its dependencies log, for example which graphics adapter was selected.

### What a build costs

Several worktrees are often built at once, on one machine. Three things keep
that affordable:

- **The development profile is made to compile fast** (`Cargo.toml`).
  Dependencies are not optimized, except those a window spends its time in:
  the terminal, text and GPUI. Debug information stops at line numbers.
  `CARGO_PROFILE_DEV_DEBUG=full` brings the rest back for a debugger.
- **Worktrees share the dependencies they compile**, through
  [sccache](https://github.com/mozilla/sccache), which the development shell
  sets as `RUSTC_WRAPPER` with a cache in `~/.cache/gypaete/sccache`. Our own
  crates are not shared. Set `RUSTC_WRAPPER` to another program before you
  enter the shell to do without it; `$RUSTC_WRAPPER --show-stats` says what it
  did. The cache can be deleted at any time.
- **Lints and tests of `nix flake check` use the development profile** as
  well. Only the package is a release build, with link-time optimization. The
  tests thus also run with debug assertions and overflow checks.

Keep `--workspace` in cargo commands, even to test one crate. With `-p`, cargo
chooses other features for some dependencies, and compiles them again.

Measured on 2026-12-24 on the machine described in
[docs/performance.md](docs/performance.md#reference-setup), with nothing else
compiling, before and after these three were in place. CPU time is that of all
the processors together. The 259 s were taken with sccache filling an empty
cache, which adds about 3% to the work.

| | Before | After |
|---|---|---|
| `cargo test --workspace --no-run` in a new worktree | 259 s (CPU 3,637 s) | 24 s (CPU 247 s) |
| The same with an empty cache, once for all worktrees | 259 s (CPU 3,637 s) | 96 s (CPU 1,159 s) |
| `nix flake check` after a change to one file | 172 s (CPU 1,791 s) | 75 s (CPU 665 s) |
| `nix flake check` after a change of dependencies | 354 s (CPU 3,508 s) | 274 s (CPU 3,351 s) |

Since 2026-12-25, `nix flake check` runs the window tests too, on a software
renderer (see [Tests](#tests)). On the same machine, while other builds kept
its processors busy (a load of 13 to 17), they took 48 to 57 s in the build
sandbox, and 79 s with a load of 25. With the graphics card,
`cargo test --workspace -- --ignored` took 68 s under a load of 27 to 30.
Nothing more is compiled for them.

The window of a development build is as quick to use as before: a frame is
built in 0.85 ms (p50, `--bench-typing`), against 0.69 ms with every
dependency optimized, and 3.3 ms with none.

### The daemon while you develop

The daemon and its sessions outlive the window and the command that started
them. After a rebuild, the daemon that answers is still the one an earlier
build started, running the earlier code.

Give your experiments a daemon of their own by setting `GYPAETE_RUNTIME_DIR`
to an empty directory: your real sessions are then out of reach of your
mistakes. What that daemon and its session hosts log goes to `daemon.log` in
that directory; `GYPAETE_LOG`, set when the daemon is started, chooses how
much.

That daemon still shares one thing with your real one: the data directory,
`~/.local/share/gypaete` unless `XDG_DATA_HOME` says otherwise, which holds
the list of repositories, the worktrees Gypaete creates and what it keeps
of the sessions to start them again. Set `GYPAETE_DATA_DIR` to another
empty directory as well, so that an experiment neither lists your
repositories nor creates worktrees among yours.

A window opened on such a daemon still starts an icon in the notification
area of your desktop, next to the one of your real sessions. Give it
`--no-tray`, as in `run-desktop --no-tray`, to have none.

When you are done, close its sessions with `gypaete close`, then stop the
daemon, with the same variables set:

```sh
gypaete daemon stop
```

Stopping the daemon alone ends no session: the hosts keep running, and the
next daemon for that directory finds them. That is also how a daemon is
replaced after a build: `gypaete daemon restart` puts the daemon of the
program it is typed with in the place of the one that runs. A session that
was there keeps its host, which is the build before: `gypaete list` names
those.

### The development version, without a terminal

`scripts/gypaete-dev` opens the window built from your checkout, from the
applications of your desktop or from a keyboard shortcut:

```sh
scripts/install-gypaete-dev    # once: adds "Gypaete (dev)" to your applications
```

At each launch it has Nix build the package from the checkout as it is. When
nothing changed, that takes well under two seconds. When the sources changed,
it takes a minute or two and a desktop notification says so. When the build
fails, the last build that worked is started instead; the reason is in
`~/.local/state/gypaete-dev/build.log`.

What to know:

- What it runs is the directory as it is at that moment, uncommitted changes
  included.
- It uses the same daemon as every other client of yours: a daemon that is
  already running stays the version it was started as. The window says so
  and offers to restart it. The icon of the notification area becomes the
  new build when that window opens, since the launcher runs it through a
  link it moves to each build; "Restart Gypaete" in its menu then replaces
  the daemon, and the windows of the build before open again as the new
  one.
- The entry holds the path of the checkout: run the installer again if the
  checkout moves. Or give it several places,
  `scripts/install-gypaete-dev ~/Code/gypaete ~/Dev/gypaete`: the entry then
  runs the first one that is there when it is used, so it works before a
  move and after it, and the same entry suits machines that keep the
  checkout in different places. An entry whose checkout is nowhere says so
  in a notification of the desktop.
- Deleting `~/.local/share/applications/gypaete-dev.desktop` removes the
  entry, and `~/.local/share/icons/hicolor/scalable/apps/gypaete-dev.svg` its
  icon.
- For a keyboard shortcut, give your desktop the path of
  `scripts/gypaete-dev` as the command to run.

It is called "dev" to keep it apart from an installed version, which does
not exist yet.

### The application for Android

It is in `phone/`, in Kotlin, over the crate `gypaete-phone`. To build it and put
it on the phone that is plugged in, with "USB debugging" in its developer options:

```sh
nix run path:.#install-phone
```

This downloads the SDK and the NDK of Android, several GB, the first time. Using
them is accepting the terms of Google for its SDK. Without a phone plugged in, it
says where the file is, to be sent to the phone and opened there.

Nix builds it from sources that are all pinned: those of this repository, the
crates of `Cargo.lock`, and the libraries Gradle downloads, each with its hash in
`phone/deps.json`. `nix build path:.#phone` gives it unsigned. `install-phone`
signs it with the key of Gradle on your computer, `~/.android/debug.keystore`,
made if there is none. One that was built on another computer does not replace
it, and has to be uninstalled first, which loses the pairings.

To work on it, a shell has the tools, with an emulator:

```sh
nix develop path:.#android
build-phone              # for phones; the last line is where the .apk is
build-phone --debug --here   # quicker, for an emulator of this computer
run-phone                # puts it on the phone that is plugged in, and opens it
lock-phone               # writes phone/deps.json again
```

There, Gradle downloads the libraries itself. `lock-phone` comes after a change
to a version or a library in `phone/`: without it, the build by Nix stops at what
is not in the list.

`nix flake check` does not build the application, for the size of the SDK. It
builds and tests `gypaete-phone`, which has all that is not drawing. After a
change to what it exports, build the application too.

## Conventions

### Commits

Use [Conventional Commits](https://www.conventionalcommits.org/):

```
feat(term): reflow the grid on resize
fix(desktop): do not drop key events while the PTY is busy
docs(adr): add 0013 on the wire format
```

Common types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`,
`chore`. Use the crate name without the `gypaete-` prefix as the scope. Keep
each commit to one logical change; it makes review and `git bisect` practical.

### Tags and CI

CI does not run on every push to `main`. It runs:

- when a tag is pushed;
- on pull requests;
- when started by hand, with `gh workflow run CI` or from the Actions page.

Once a week it also checks the dependencies against the advisory database,
and nothing else.

Between two tags, then, your own run of `nix flake check path:.` is the only
thing that says `main` is sound. Gypaete runs it too, through `.gypaete/check`, before it
merges several worktrees at once.

A tag is created when a roadmap milestone is finished, at an intermediate
state that matters enough to be checked and kept as a reference, or when the
owner asks for one. Tags are annotated and named `vMAJOR.MINOR.PATCH`. The
tagged commit carries the same version in `Cargo.toml`.

### Versions

Gypaete runs on several devices that are not updated at the same moment, and
the number of a version says whether two of them work together. While the
major number is 0:

- the **patch** number goes up for a version that works with the devices that
  are not updated yet, less what is new;
- the **minor** number goes up when every device has to be updated.

So all the versions of one minor number work together, less what is new in the
later ones: 0.3.5 with 0.3.0 as well as with 0.3.4. Until the minor number
changes, nothing is taken out of the protocols and nothing in them changes its
type or its number. It is not the number of a milestone. The number changes when the
owner decides to make a version, on `main`, never on a branch of work.

Each program says its version and its commit with `--version`, and to the
others when they connect. The commit is the one that was checked out: the same
from cargo, from Nix in a clone and from an archive of GitHub. What was not
committed is not told. It is `unknown` for a package that Nix builds in a
worktree, whose `.git` only names a directory Nix does not copy, and for a
build by cargo outside a checkout. After a commit, cargo compiles the four
programs again and nothing else: 6 s on 2026-12-31, other builds running. Nix
compiles nothing again for a commit that leaves the sources as they were, and
the result is still the same build: nothing offers to restart the daemon.

To make a version, in the development shell, on `main`:

1. Run `scripts/compatibility`. It compares the schemas of the protocols, with
   `buf`, with those of every tag that has the minor number of the last one.
   Then it has the programs of the first and of the last of these tags work
   together with those of the checkout: a client of each with a daemon of the
   other, a session kept by the daemon of the other, the data directory of one
   read by the other, two links that pair. `scripts/compatibility <commit>`
   does it with the version at any commit. It ends with 1 when the versions do
   not work together, and with 2 when it could not tell, as when one does not
   build.
2. Raise the patch number, or the minor number if it failed and what it found
   is meant: `version` in `Cargo.toml`, then `cargo update --workspace
   --offline` for `Cargo.lock`.
3. Run `nix flake check path:.`, commit, tag and push the tag:

   ```sh
   git tag -a v0.3.1 -m "What is new, in a line"
   git push origin v0.3.1
   ```

The first tag is an exception: there is no version before it to try, and
`Cargo.toml` says 0.3.0 already. Only the third step is left, with `v0.3.0`.

It is not part of `nix flake check` because of its cost, and because Nix cannot
read the history of the repository. On 2026-12-31, other builds running, Nix
took 13 minutes to build a version from six days before, dependencies
included; that is done once for each version. The rest took 14 to 19 s for one
version, once cargo had built the checkout. A command or a request that only
the later version has is not a failure, as long as the earlier one is said to
be older. One that a version refuses though its own schema has it is one.

### Architecture decisions

A decision that is expensive to reverse gets an
[architecture decision record](docs/adr/README.md): a choice of dependency that
is hard to swap, a process boundary, a protocol, a data model, a security
property. How the window looks and behaves does not need one. If a change
contradicts an accepted ADR on one of those subjects, write a new ADR that
supersedes it in the same pull request. Do not edit the old one beyond its
status line.

### Code

- `cargo fmt` formatting, clippy clean. Do not silence a lint without a comment
  saying why.
- Keep the dependency direction: `gypaete-term` has no UI dependency;
  `gypaete-desktop` holds rendering and input and as little logic as possible.
  Logic placed in the UI crate has to be rewritten for the daemon and for the
  Android client.
- No polling. React to events (PTY readiness, hooks, filesystem notifications).
  A timer that wakes up to check something is a bug to design away. The one
  exception is what git remotes have
  ([ADR-0035](docs/adr/0035-the-daemon-talks-to-remotes.md)).
- Wrap what is hard to replace (terminal emulation, PTY, UI toolkit, git,
  later the transport) behind our own types, so a dependency can be swapped
  without touching its users.
- Never copy code from Zed's application crates. They are GPL-licensed; only
  GPUI itself is Apache-2.0. See
  [ADR-0012](docs/adr/0012-dual-license-mit-or-apache-2.0.md).

### Tests

There are seven kinds, from the cheapest to the most complete:

- **Unit tests**, next to the code: escape sequences in, grid out; keys in,
  bytes out.
- **Terminal tests** (`crates/gypaete-term/tests/`): a real program in a real
  pseudo-terminal, with assertions on the grid a client would draw. No window.
- **Host, daemon and client tests** (`tests/` of each of those crates): a
  session host or a daemon inside the test process, real programs in real
  pseudo-terminals, and the protocol spoken over real sockets.
- **Command-line tests** (`crates/gypaete-cli/tests/`): the real `gypaete`
  program, with its daemon and its hosts as separate processes, in a
  directory of their own that the test cleans up.
- **Window tests** (`crates/gypaete-desktop/src/window_tests.rs`): the same,
  through a real GPUI window that is rendered to an image instead of a screen.
  They press keys and look at pixels. They need a graphics adapter and fonts,
  so plain `cargo test` skips them (they are marked `#[ignore]`):
  `cargo test --workspace -- --ignored` runs them on your graphics adapter,
  while you work on the desktop crate. `nix flake check`, and with it
  `.gypaete/check` and CI, runs them in the build sandbox, on lavapipe, the
  Vulkan renderer of Mesa that runs on the processor, and with the DejaVu
  fonts the flake gives: what they draw there does not depend on the
  graphics card. (No CI run has had them yet.) Set
  `GYPAETE_SCREENSHOT_DIR` to a directory to keep the images they render.
  The pictures of the README are window tests as well (see below): without
  `GYPAETE_README_DIR`, they are played and write nothing.
- **Icon tests** (`crates/gypaete-tray/tests/`): the real `gypaete-tray` on
  a session bus the test starts for itself, so that nothing reaches the bus
  of your desktop, read and clicked as the panel of a desktop would. They
  need `dbus-daemon` on the `PATH`, which the development shell provides,
  and run in `nix flake check` and in CI.
- **Compatibility tests** (`crates/gypaete-cli/tests/compatibility.rs`): the
  programs of an earlier version with those of the checkout, when
  `scripts/compatibility` names them. In any other run the programs of the
  checkout meet themselves.
- **The numbers of the protocol** (`crates/gypaete-proto/tests/numbers.rs`):
  each means what it means on `main` and on `origin/main`, whose builds are in
  use. A merge of two branches that took the same number fails it when the
  number of `main` was the one that changed. It asks git, so it compares nothing
  in `nix flake check` nor in CI: run `cargo test --workspace a_number_means`
  after a merge that touched `proto/`.

Rules:

- Logic that does not need a window goes in a crate that does not depend on
  GPUI, where it is cheap to test.
- A bug fix comes with a test that fails without the fix.
- Performance claims come with a measurement and the command that reproduces
  it. [docs/performance.md](docs/performance.md) holds the current numbers and
  the budgets.

### The pictures of the README

`scripts/readme-images` makes them again, in `docs/images/`: the real window,
drawn off screen, on a project that does not exist and with programs that
stand for the agents. What happens in them is written in
`crates/gypaete-desktop/src/window_tests/readme.rs`. It needs what the window
tests need, and the development shell for `img2webp`. Never use a picture of
real sessions.

Make them again when the window has changed enough for the README to show
something else, not at each change: every version of them stays in the history
of the repository, and `path:.` copies those that are there to the Nix store.
`README_IMAGES_TO=/tmp/pictures scripts/readme-images cockpit` makes some of them,
elsewhere, to look at.

### Dependencies

`cargo-deny` enforces the policy written in `deny.toml`: allowed licenses,
no dependency from an unknown registry or git repository, no wildcard version.
A new dependency must have a license compatible with `MIT OR Apache-2.0`
distribution; an exception is a named entry in `deny.toml` with its reason.
Prefer a small dependency you understand to a large one you do not.

## Pull requests

1. Branch from `main`.
2. Keep the change focused; split unrelated work.
3. Make sure `nix flake check path:.` passes.
4. Describe what changed and why, and how you verified it.

## Licensing of contributions

Gypaete is dual licensed under MIT or Apache-2.0, at the user's option. Unless
you explicitly state otherwise, any contribution intentionally submitted for
inclusion in this project by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.
