# ADR-0004: GPUI for the desktop UI

- Status: Accepted
- Date: 2026-12-22

## Context

The owner ranks native rendering highest among the UI qualities: low input
latency, smooth rendering, small memory and CPU footprint. Zed is the reference
for how the application should feel. The desktop UI has to draw terminals and,
later, large diffs.

Facts about GPUI as of December 2026, from the announcement and gpui.rs:

- GPUI is the UI framework Zed is built on. Since 2026-12-09 it lives in its
  own repository, is published on crates.io, and is licensed Apache-2.0.
- It runs on macOS, Windows, Linux (Wayland and X11) and the web. iOS is
  labelled experimental. Android is not mentioned.
- It is pre-1.0: releases can introduce breaking changes.
- On Linux it needs a graphics driver with a compatible Vulkan or OpenGL
  adapter, and the Vulkan loader.
- Zed's own application crates, including its terminal view, are GPL-licensed.
  Only GPUI is Apache-2.0.

OxiMux, a comparable cockpit, is built on GPUI with the gpui-kit component
library, according to its README.

## Decision

The desktop client is a GPUI application. A component kit built on GPUI
(gpui-kit) may be adopted when the first standard widgets are needed; the
milestone 0 prototype only draws a terminal and uses none.

GPUI and its companion crates are upgraded deliberately and together.
`Cargo.lock` records the exact versions in use: 0.3.0 for the prototype.

The UI crate stays thin: rendering and input. Logic lives in crates that do not
depend on GPUI.

We never copy code from Zed's GPL crates. Anything we need beyond GPUI itself,
such as the terminal view, is written from scratch.

## Consequences

- Rendering is GPU-accelerated and native on all three desktop platforms, on a
  framework proven on the same workload: terminals and large text views.
- Breaking changes will arrive with upgrades. Upgrading on purpose, and keeping
  logic out of the UI crate, bound their cost.
- The framework has just moved to its own repository. Documentation and
  ecosystem are thinner than for older toolkits; reading GPUI's source is part
  of the work.
- No Android: the phone client needs a separate UI
  ([ADR-0008](0008-android-client-on-shared-rust-core.md)).
- Packaging on NixOS must provide the graphics and windowing libraries GPUI
  loads at run time. Milestone 0 verified it under Wayland with a Vulkan
  adapter: the flake puts the Vulkan loader, Wayland, libxkbcommon and the X11
  libraries on the library path, in the development shell and for the packaged
  binary. X11 itself has not been tried.
- GPUI can open a window without a display and render it to an image with its
  real renderer. The prototype's window tests rely on it to press keys and
  check pixels, which keeps a thin UI crate testable.
- The terminal view is ours to write and maintain.

## Alternatives considered

- **A web view (Tauri).** One UI shared with mobile and a huge ecosystem.
  Rejected because a web engine is exactly what the owner wants to avoid.
- **Other native Rust toolkits (egui, iced, Slint).** Viable. GPUI was
  preferred because it is proven on this exact workload and already carries a
  comparable application; the others were not evaluated in depth.
- **A terminal UI (ratatui).** The lightest option and usable over SSH.
  Rejected because nesting terminals inside a terminal UI, reviewing diffs with
  comments, and a phone client all get harder.

## References

- [GPUI in its own repository](https://zed.dev/blog/gpui-own-repository), [gpui.rs](https://gpui.rs/)
- [OxiMux README](https://github.com/nhtera/OxiMux)
- [ADR-0012](0012-dual-license-mit-or-apache-2.0.md) on why GPL code cannot be copied
