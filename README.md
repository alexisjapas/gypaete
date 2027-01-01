<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo-light.svg" alt="Gypaete" width="280">
  </picture>
</h1>

<h3 align="center">Run coding agents in parallel. Know which one needs you.</h3>

<p align="center">
  A native desktop cockpit for Claude Code, Codex and the others. In development, on Linux.
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/cockpit-dark.webp">
    <img src="docs/images/cockpit-light.webp" width="1040" alt="Four agents work side by side. One waits for an answer and gets it. Another one has finished: its changes are read beside its terminal and merged, and a bearded vulture eats the bones of its branch.">
  </picture>
</p>

- **See who waits.** Each agent shows that it works, waits for you or has
  finished, and what it asks.
- **Keep them apart.** One task, one git worktree, one branch, in one click.
- **Review and merge in place.** Read the changes beside the terminal, comment
  on a line for the agent, merge.
- **Close the window.** The agents keep running, through an upgrade too.
- **Keep your tools.** The agents are the real command-line programs, with the
  account you already have. Nothing to sign up for.

## Try it

```sh
nix run "https://github.com/alexisjapas/gypaete/archive/refs/heads/main.tar.gz"
```

You need Linux and [Nix](https://nixos.org/download/) with flakes. The first run
compiles everything, which takes a while. Then add a repository, press its `+`,
and tell the agent what to do.

## Where it stands

Early, and changing every day. Claude Code is supported best, Codex shows its
status, and anything else runs as a plain terminal. It is developed on NixOS and
Wayland, and was not tried elsewhere yet. Being tried now: several computers in
one window, and an application for your phone.

[User guide](docs/guide.md) ·
[What works today](docs/status.md) ·
[Roadmap](docs/roadmap.md) ·
[Architecture](docs/architecture.md) ·
[Contributing](CONTRIBUTING.md)

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. The
[fonts of the window](crates/gypaete-desktop/fonts) are under the SIL Open Font
License 1.1.
