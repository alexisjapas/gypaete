# ADR-0070: A phone runs the link in its application, and is paired by a code it reads

- Status: Accepted
- Date: 2027-01-01
- Refines: [ADR-0008](0008-android-client-on-shared-rust-core.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
  [ADR-0068](0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md)

**In short.** The phone reaches the computers of its user the way another
computer does, and nobody reaches the phone. It is paired by reading a code on
the screen of a computer; the user says yes there, once, after comparing six
digits. A paired phone can do what someone at the keyboard can. It is connected
only while the application is on its screen.

## Context

The owner wants to see from a phone what waits for them, answer it, allow a
command and merge, away from home too (2026-12-31). ADR-0008 chose Kotlin for
what is shown and Rust for the rest.

Between two computers, a program of its own, `gypaete-link`, holds the
connections, and the clients speak to it through sockets (ADR-0050). Android
gives an application no program that stays behind it, and stops what it does
soon after it leaves the screen.

Two computers are paired by a line of text or by a click, with a yes on both
(ADR-0051). Nobody types such a line on a phone. A phone is often on another
network than the computer, at the very moment it is paired too.

## Decision

**The application runs the link inside its own process**, with the same sockets
in a folder that only it can open. The client core is the one of the window,
unchanged. The crate `gypaete-phone` puts both behind a few coarse calls for
Kotlin, through UniFFI.

**A phone lets nobody in.** It has no daemon. A computer keeps it in its list
with a mark, shows it apart from the computers, and never dials it.

**It is paired by a code it reads with its camera.** The code holds the line of
ADR-0051: the key of the computer, where it is, and a secret that serves once
and lasts two minutes. The phone says yes by itself, since its user just pointed
it at the code. The computer shows six digits, as the phone does, and its user
says whether they are the same: nothing is paired without that.

**The code works from another network** when the user said that their computers
are reached from anywhere. While it is shown, and only then, a computer listens
to an unknown key that comes through its relay, for a pairing alone, and only
if it has the secret. Without it, the stranger is turned away without a word and
the pairing goes on, or anyone with the key of the computer could end every one.
The phone uses the relays of its computers, and no other.

**The phone is connected only while the application is seen.**

**What it can do is what a paired computer can.** Of its own it asks for less: it
merges only what was reviewed, with no point left open, up to date with the main
branch and without a question of its agent, and pushes nothing. This is a
restraint of the application, not a wall: whoever holds the phone unlocked can
type in the terminals. A lost phone is forgotten on each computer.

## Consequences

- What is fixed in the link or in the client core is fixed on the phone.
- No notification reaches the phone while the application is not on its screen.
  It needs the push service of Google and a server, which the roadmap has for
  later.
- A phone that is stolen unlocked is a shell on every computer it is paired
  with, until it is forgotten there. The application asks for no code or
  fingerprint of its own.
- A `gypaete-link` of before this decision does not know the mark. If one
  writes the list again, the phone becomes a computer that never answers:
  pairing it again repairs it.
- The application is built with the tools of Google, whose terms one accepts
  by using them, and with libraries that Gradle downloads. It is not part of
  `nix flake check`, which builds and tests the Rust core alone. ADR-0008 wanted
  a build that Nix reproduces: that is still to be done.
- UniFFI is under the MPL-2.0, as three crates of GPUI are.

## Alternatives considered

- **A connection of its own for the phone, straight to the daemon.** Less runs
  on the phone, but pairing, relays and refusals would exist twice.
- **A background service on the phone.** It could tell of what waits. Android
  shows it all the time, limits it more with each version, and it costs battery
  with one connection for each computer.
- **A yes on both, as between computers.** The phone is in the hand that
  pointed it at the code: a second yes there protects from nothing more.
- **No digits, the secret being enough.** Someone who photographs the screen
  would be paired without a sign. With the digits, the user sees another phone
  come.
- **Fewer rights for a phone, kept by the daemon.** It would limit a lost phone.
  Answering an agent is typing in its terminal, so a phone that can do it has a
  shell. Worth coming back to once permissions are answered through the daemon.

## References

- [UniFFI](https://mozilla.github.io/uniffi-rs/)
- [ADR-0069](0069-one-relay-at-a-time-and-what-a-refused-stranger-can-see.md)
