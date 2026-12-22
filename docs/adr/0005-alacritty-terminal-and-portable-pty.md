# ADR-0005: `alacritty_terminal` and `portable-pty` for the terminal core

- Status: Accepted
- Date: 2026-12-22

## Context

Running agents in a pseudo-terminal
([ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md)) needs
two things: a portable way to create a pseudo-terminal and start a program in
it, and a terminal emulator core that turns the program's output into a grid of
cells with a cursor and a scrollback. Agent interfaces are demanding terminal
applications: alternate screen, true color, wide characters, mouse reporting,
bracketed paste. Writing a correct emulator is a multi-year project, so this is
a dependency, and one that is expensive to change.

Options as of December 2026:

- `alacritty_terminal`: the emulator core of the Alacritty terminal, in Rust,
  available under the Apache-2.0 license. OxiMux uses it together with
  `portable-pty`, according to its README.
- `libghostty-vt`: the emulator core extracted from Ghostty, with Rust
  bindings at version 0.2.0. Its documentation warns that breaking changes are
  expected and that the library is not thread-safe; its `-sys` crate fetches
  the Ghostty sources and builds them with Zig.
- `portable-pty`: pseudo-terminal abstraction from the WezTerm project,
  covering Unix pseudo-terminals and the Windows equivalent (ConPTY).

## Decision

The terminal core, `gypaete-term`, uses `portable-pty` to run programs in a
pseudo-terminal and `alacritty_terminal` to emulate the terminal.

Both are wrapped. The rest of the code base depends on `gypaete-term`'s own
types and never names either crate.

`gypaete-term` has no UI dependency.

## Consequences

- A mature emulator, written in Rust, with no foreign build step. The build
  stays a plain `cargo build`, which keeps Nix packaging simple.
- One abstraction covers Linux, macOS and Windows pseudo-terminals.
- `alacritty_terminal`'s interface follows Alacritty's needs and can change
  between releases. The wrapper confines the impact to one crate.
- Because the core has no UI dependency, it can be tested headlessly and moved
  into the daemon in milestone 1 without change.
- Terminal features are bounded by what `alacritty_terminal` supports; inline
  image protocols, for example, are not a goal.

## Alternatives considered

- **`libghostty-vt`.** A strong emulator with good prospects. Not chosen now:
  its Rust bindings are at 0.2 with breaking changes announced, the threading
  constraints need care, and a build that fetches sources and compiles them
  with Zig is at odds with sandboxed Nix builds. Worth revisiting when it
  stabilizes; the wrapper makes that possible.
- **Other Rust emulator crates (`wezterm-term`, `vt100`).** Not evaluated in
  depth.
- **Writing an emulator.** Rejected: years of work unrelated to the product.

## References

- [libghostty-vt documentation](https://docs.rs/libghostty-vt/latest/)
- [OxiMux README](https://github.com/nhtera/OxiMux)
