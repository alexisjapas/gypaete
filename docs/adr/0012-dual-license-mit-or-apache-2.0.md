# ADR-0012: Dual license, MIT or Apache-2.0

- Status: Accepted
- Date: 2026-12-22

## Context

Gypaete is open source. A license has to be chosen before the first public
commit, because changing it later requires the agreement of every contributor.

Relevant facts:

- Most of the Rust ecosystem, including the Rust project itself, is dual
  licensed under MIT or Apache-2.0.
- The main dependencies are permissive. GPUI is Apache-2.0.
- Zed's application crates are GPL-licensed. Code copied from them, for
  example its terminal view, could not be distributed under a permissive
  license.
- Comparable projects use permissive licenses: Orca is MIT and OxiMux is
  Apache-2.0, according to their READMEs.

## Decision

Gypaete is licensed `MIT OR Apache-2.0`, at the user's option. The repository
carries both texts as `LICENSE-MIT` and `LICENSE-APACHE`, and every crate
declares `license = "MIT OR Apache-2.0"`.

Copyright is held by "The Gypaete contributors". There is no contributor
license agreement: contributions are accepted under the same dual license, as
stated in `CONTRIBUTING.md`.

No code is copied from GPL-licensed sources, Zed's application crates in
particular. Depending on GPUI is fine; copying from the editor built on it is
not.

`cargo-deny` checks the license of every dependency against the list in
`deny.toml`, as part of `nix flake check`.

## Consequences

- Anyone can use, modify and redistribute Gypaete, including in closed
  products. Nothing obliges a fork to publish its changes.
- Apache-2.0 brings an explicit patent grant; MIT brings the widest
  compatibility, including with GPLv2 projects. Offering both gives users the
  better of the two for their case.
- The project follows the convention Rust developers expect, which removes a
  question for contributors and for dependents.
- Features that Zed already implements have to be written again rather than
  borrowed.
- A dependency under the GPL, the AGPL or the LGPL cannot be added without
  revisiting this decision; `cargo-deny` rejects it.
- Dependencies under MPL-2.0, whose copyleft stops at the file, are accepted
  when used unmodified, each one as a named exception in `deny.toml`. There
  are three today, all brought in by GPUI: `cbindgen` (a build tool), `dwrote`
  (Windows only) and `option-ext`.

## Alternatives considered

- **MIT only.** Shortest and best known. No patent grant.
- **Apache-2.0 only.** Patent grant included. Incompatible with GPLv2.
- **GPL-3.0 or AGPL-3.0.** Keeps forks open and would allow reusing Zed's code.
  Rejected: it limits who can adopt or embed the project, and the project does
  not need copyleft to reach its goals.

## References

- [Rust API Guidelines: licensing](https://rust-lang.github.io/api-guidelines/necessities.html#crate-and-its-dependencies-have-a-permissive-license-c-permissive)
- [GPUI in its own repository](https://zed.dev/blog/gpui-own-repository) for GPUI's license
