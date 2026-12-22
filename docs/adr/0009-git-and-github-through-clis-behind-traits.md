# ADR-0009: Git and GitHub through their CLIs, behind traits

- Status: Accepted
- Date: 2026-12-22

## Context

Gypaete creates and removes worktrees, reads status and diffs, commits and
pushes, and later opens pull requests and reads CI results. GitHub is the only
forge targeted during the experimental phase.

There are three ways to talk to git from Rust: run the `git` program, link
libgit2 through the `git2` crate, or use gitoxide (`gix`), a pure-Rust
implementation. For GitHub: run the `gh` program, or call the REST and GraphQL
interfaces directly.

The user's git setup is not ours to reinterpret: configuration, hooks,
credential helpers, commit signing, and whatever the installed git version
does with worktrees must behave exactly as they do in the user's terminal.

A case met in this very repository in December 2026: it uses git's SHA-256
object format. The `git` program (2.56) handles it like any other repository.
Nix (2.35 and 2.36), which reads repositories through libgit2, refuses to open
it: `unknown object format 'sha256'`.

## Decision

The git layer, `gypaete-git`, runs the user's `git` program and reads its
stable machine-readable output formats. It is exposed to the rest of the code
through an internal trait.

GitHub operations run the `gh` program, behind a second trait that represents
a forge.

Callers depend on the traits, never on the fact that a process is spawned.

Changes in a worktree are detected through filesystem notifications, not by
running git on a timer.

## Consequences

- Behaviour matches the user's terminal by construction, including worktrees,
  hooks, signing and credentials.
- No C library to build and link.
- Authentication to GitHub is whatever `gh` already has. Gypaete handles no
  token.
- Each operation spawns a process. That cost has to be measured, and kept off
  hot paths with caching and event-driven refresh.
- Output parsing depends on git's porcelain formats. They are documented as
  stable, but the minimum supported git version must be stated and checked at
  start-up.
- `git`, and `gh` for GitHub features, must be installed. Their absence has to
  produce a clear message, not a failure deep in a feature.
- GitHub features are bounded by what `gh` exposes.

## Alternatives considered

- **gitoxide (`gix`).** Pure Rust and fast, attractive for read-heavy paths
  such as status and diff. Not chosen as the base because behaviour must match
  the user's git exactly, including for write operations on worktrees. It can
  be introduced behind the trait for specific read paths if measurements
  justify it.
- **libgit2 (`git2`).** Mature and in-process. A C dependency, and its handling
  of configuration, credentials and hooks differs from the git program's. The
  SHA-256 case above shows how such a library can lag behind the program.
- **GitHub's REST and GraphQL interfaces directly.** Full control and no
  dependency on `gh`, at the price of an authentication flow of our own. A
  candidate for later, as another implementation of the forge trait, along
  with other forges.

## References

- OxiMux's git crate consists of "git CLI wrappers, status poller, diff
  parser", according to its [README](https://github.com/nhtera/OxiMux)
  (December 2026).
