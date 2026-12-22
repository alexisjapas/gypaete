# ADR-0008: Android client in Kotlin on a shared Rust core

- Status: Accepted
- Date: 2026-12-22

## Context

The phone client comes on Android first. Its scope is supervision: see the
status of every session, look at an agent's terminal, send a prompt, answer a
permission request. It is not meant to match the desktop.

The owner wants native rendering, and the desktop toolkit, GPUI, does not
target Android ([ADR-0004](0004-gpui-for-the-desktop-ui.md)). The phone client
therefore needs its own UI. What must not be written twice is everything under
the UI: the transport, the protocol, the handshake and versioning, the
synchronization of state, and terminal emulation if the client runs it.

UniFFI is a tool from Mozilla that generates Kotlin and Swift bindings for a
Rust library.

## Decision

The Android client is a Kotlin application with a Jetpack Compose UI.

Everything below the UI comes from `gypaete-client`, the same Rust client core
the desktop application uses, exported to Kotlin through UniFFI.

The Kotlin layer contains presentation only.

## Consequences

- A native Android UI, with native notifications, background behaviour and
  system integration.
- Protocol and connection logic exist once. A protocol change is made in one
  place and reaches both clients.
- An iOS client can later be a SwiftUI application on the same core.
- Two UI code bases to maintain, in two languages.
- The interface exposed through UniFFI must stay coarse and stable. A chatty
  boundary between Kotlin and Rust would cost performance and make every
  change touch both sides.
- A terminal view has to be written for Compose, fed by the Rust core.
- The build combines Cargo cross-compilation for Android targets with Gradle.
  Making that reproducible with Nix is work to be done in milestone 4.
- `gypaete-client` must compile for Android, which constrains its
  dependencies from the start.

## Alternatives considered

- **React Native or Expo.** Fast to build and covers iOS at once; OxiMux's
  phone client is built this way, according to its README. Rejected for the
  same reason as a web view on the desktop: the owner wants native rendering.
- **Flutter with a Rust bridge.** Good performance and one UI for both mobile
  platforms. A third language and toolkit in the project.
- **A web application served by the daemon.** By far the cheapest, with no
  store and no build chain. Limited background behaviour and notifications,
  and no native feel. A reasonable fallback if the native client proves too
  costly.
- **GPUI on Android.** Not available as of December 2026.
- **A separate Kotlin implementation of the protocol.** No bridge to maintain,
  but two implementations that drift apart.

## References

- [UniFFI](https://mozilla.github.io/uniffi-rs/)
- [gpui.rs](https://gpui.rs/) for GPUI's supported platforms
- [OxiMux README](https://github.com/nhtera/OxiMux)
