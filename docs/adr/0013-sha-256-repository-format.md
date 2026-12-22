# ADR-0013: Keep the repository in git's SHA-256 object format

- Status: Accepted
- Date: 2026-12-22

## Context

This repository was created on GitHub with git's SHA-256 object format, where
git has used SHA-1 object names until now. The question came up during
milestone 0, before the first commit, because Nix could not open the
repository.

Facts as of December 2026:

- GitHub offers SHA-256 repositories as a public preview since 2026-12-03. The
  format is chosen when the repository is created and cannot be changed
  afterwards. The same announcement says SHA-256 becomes the default for new
  repositories in Git 3.0.
- The `git` program (2.56 here) handles the repository like any other.
- Released versions of Nix (2.35 and 2.36 were tried) read git repositories
  through libgit2 and fail with `unknown object format 'sha256'`. Support was
  merged into Nix's development branch on 2026-12-19, and a development build
  (`2.37pre20261220`) opens this repository with a plain `nix develop`. No
  release contains it yet.
- Whether `nix run github:...` works on a SHA-256 repository has not been
  verified; the author of the Nix change wrote that the GitHub part needed
  more work.
- Other tools lag. A community tracker, "Are We SHA-256 Yet?", lists Cargo's
  git dependencies and VS Code's git integration as apparently unsupported,
  and gitoxide and lazygit as partially supported. Its entries are not all
  dated.
- Changing the format later means creating a new repository in which every
  commit has a different name. When the question came up the repository was
  empty, so changing it then would have cost nothing.

Gypaete manages git repositories for its users
([ADR-0009](0009-git-and-github-through-clis-behind-traits.md)), so it will
meet SHA-256 repositories whatever format its own repository uses.

## Decision

The repository stays in the SHA-256 object format.

Until a released version of Nix reads such repositories, every Nix command in
this repository uses the `path:.` flake reference, as described in
`CONTRIBUTING.md`.

## Consequences

- The project uses, every day, the format that git is moving to. The git layer
  is exercised against it from its first line, instead of discovering it in a
  user's repository.
- `path:.` has costs while it lasts: Nix copies the whole directory to its
  store when something changes, so build output must stay outside the tree,
  and Nix sees untracked files, so a file missing from git is only noticed in
  CI.
- Users may not be able to run the application with `nix run github:...`
  until Nix's GitHub fetcher handles SHA-256. This has to be checked after the
  first push, and again before the project is announced.
- Some tools cannot open the repository yet. A contributor's editor or git
  front end may be one of them.
- The feature is a preview on GitHub's side and may change.
- Reversing this decision means a new repository and new commit names.

## Alternatives considered

- **Recreate the repository with SHA-1.** The widest compatibility today, and
  free while the repository was empty. SHA-1 repositories are not going away,
  so it was a sound choice. Not taken: the Nix problem that motivated it is
  fixed upstream, SHA-1 is the outgoing default, and the project would lose
  the daily exercise of the format its users will bring.
- **Require a development build of Nix.** It removes `path:.` today. Rejected
  as a requirement: contributors and CI should work with a released Nix.

## References

- [SHA-256 Git repositories are now in public preview](https://blog.github.com/changelog/2026-12-03-sha-256-git-repositories-are-now-in-public-preview/), GitHub changelog, 2026-12-03
- [NixOS/nix#16997](https://github.com/NixOS/nix/pull/16997), "Support sha256 git repositories", merged 2026-12-19
- [Are We SHA-256 Yet?](https://github.com/qnighy/are-we-sha256-yet)
