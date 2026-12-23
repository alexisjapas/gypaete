# ADR-0014: Protocol Buffers messages in length-prefixed frames

- Status: Accepted
- Date: 2026-12-22, accepted on 2026-12-23

## Context

Milestone 1 introduces two protocols: between clients and the daemon
([ADR-0002](0002-daemon-per-machine-with-thin-clients.md)), and between the
daemon and each session host
([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). Both need a
wire format.

What the format has to survive:

- The two ends are upgraded independently. A phone application updates on its
  own schedule, a daemon on a VPS lags behind the desktop, and a session host
  keeps running the version it was started with for as long as its agent runs,
  under daemons that are upgraded in the meantime.
- Most of the volume is terminal content, which is binary.
- Every peer is written in Rust for now: the Android client goes through the
  shared Rust core ([ADR-0008](0008-android-client-on-shared-rust-core.md)).
  That may not stay true once plugins exist.

A format that breaks when a field is added would turn every release into a
flag day, and would make a daemon upgrade cut off the sessions started before
it.

## Decision

Messages are encoded as Protocol Buffers (proto3). The schema is a `.proto`
file in `gypaete-proto`, compiled at build time by `prost-build`; the protocol
compiler `protoc` comes from the Nix shell. The `.proto` file is the reference
for the protocol.

On a stream, each message is preceded by its length as four bytes, little
endian. A frame longer than 16 MiB is a protocol error and closes the
connection.

A connection starts with a handshake that never changes: the connecting side
sends the range of protocol versions it speaks, the accepting side answers
with the version it chose or with a refusal that says why. The client protocol
and the host protocol are numbered separately.

Rules for changing the schema, taken from the Protocol Buffers guide:

- a field number is never reused and never changes meaning; a removed field is
  marked `reserved`;
- within a protocol version, changes are additions only: new fields, new
  messages, new enum values;
- a receiver ignores fields it does not know, treats an unknown enum value as
  "unknown" rather than as an error, and answers a request it does not know
  with an "unsupported" error instead of closing the connection;
- anything else needs a new protocol version, negotiated in the handshake.

The generated types stay inside `gypaete-proto`. The rest of the code base
sees the project's own types, converted and validated at the boundary.

## Consequences

- Adding a field or a message does not break an older peer. This is what lets
  a new daemon keep driving the hosts of sessions started before its upgrade.
- The schema is one file, readable without knowing Rust, and a compiler checks
  it. A tool can later refuse a change that breaks compatibility.
- The build needs `protoc`, and `prost-build` with its dependencies at build
  time. The Nix flake provides them; building outside the Nix shell requires
  installing `protoc`.
- Generated types are awkward to use directly (enums as integers, optional
  wrappers), so there is a conversion layer to write and to test for every
  message. It is also where input from another process gets validated.
- The messages are not readable on the wire. Debugging needs a tool that
  decodes them; none exists yet.
- Terminal cells are packed into byte fields rather than modelled as one
  message per cell, which would cost several bytes of overhead per cell. The
  layout of those bytes is specified in the `.proto` file's comments and is
  outside what the Protocol Buffers rules protect: changing it means a new
  field.

## Alternatives considered

- **`serde` with a self-describing binary format (MessagePack, CBOR).** Least
  code: the project's own types derive their encoding. Fields are identified
  by name, so renaming one is a silent break, and an unknown enum variant
  fails the whole message unless every enum declares a catch-all from the
  start. Compatibility would rest on convention alone.
- **`serde` with a compact format that is not self-describing (postcard,
  bincode).** Smallest and fastest. Adding a field breaks every older peer, so
  each change needs a new protocol version and the old types kept alongside.
- **JSON.** Readable with standard tools. Binary content has to be encoded as
  text, on the path where volume and latency matter most.
- **Zero-copy formats (Cap'n Proto, FlatBuffers).** They avoid a decoding
  step. Nothing measured so far says decoding is a cost worth their more
  constrained APIs; the frames are a few kilobytes.
- **Protocol Buffers with hand-written `prost` annotations and no `.proto`
  file.** Same bytes on the wire, no `protoc` and no build script. Rejected
  because the schema would only exist as Rust code, and because nothing would
  check hand-written field numbers against each other.

## References

- [Updating a message type](https://protobuf.dev/programming-guides/proto3/#updating),
  Protocol Buffers language guide.
- [`prost`](https://github.com/tokio-rs/prost), version 0.14 on crates.io in
  December 2026.
