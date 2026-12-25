# ADR-0051: Two computers are paired by a code shown on both, and either one forgets the other

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** Pairing is asked for on one computer and accepted on the
other, both in front of the user, on the same local network. Each one shows
six digits made from the two keys; the user checks that they are the same
and says so on both. Each computer then keeps the key of the other. Either
one forgets the other at any time, and its connections end at once. Pairing
goes both ways: each computer can then drive the other, as the owner asked on
2026-12-25.

## Context

A paired computer can type into every terminal of the other: it is shell
access as the user there
([ADR-0007](0007-iroh-for-remote-transport-and-pairing.md)). Pairing is the
one moment when a stranger could become such a computer, and forgetting is
what ends it.

ADR-0007 planned a QR code that the phone reads, with the public key of the
daemon and a secret that is used once. Two computers have no camera to read
it with, as the owner said on 2026-12-25. They are usually side by side when
they are paired, on the same local network, and the owner is in front of
both.

What iroh gives, read in iroh 1.7.0 on 2026-12-25: a connection is
authenticated by the keys of both ends, in the handshake of TLS, and each end
knows the key of the other from it (`Connection::remote_id`). To connect, one
end has to know the key of the other beforehand, and an address or a way to
find one.

## Decision

**Each computer has a key of its own**, made when it is first paired, in its
data directory, readable by the user only. The computers it is paired with
are a list in the same directory: for each, its key, the name the user gave
it (its host name by default), when it was paired and when it was last
connected.

**Pairing is asked for on one computer**, by "Pair a computer" in the window
or `gypaete pair`. For two minutes, that computer announces on the local
network that it can be paired, with its key and its addresses. **On the
other**, "Pair with a computer" lists those that announce it. Choosing one
connects to it: each end now has the key of the other, from the handshake.

**Both show the same six digits**, which are computed from the two keys and
from a random number of each end; the end that connects sends a hash of its
number before it learns the other one, so that nobody between the two can
choose numbers that give the same digits. This is the numeric comparison of
Bluetooth and the short authentication string of ZRTP. The user checks that
the two codes are the same and accepts on both. Only then does each computer
keep the key of the other. A refusal on either, a code that differs, or two
minutes that pass, end it, and nothing is kept.

**Pairing goes both ways.** Once paired, each computer lets the other in and
reaches it: the owner starts work on the desktop from the laptop and on the
laptop from the desktop. Accepting connections is a setting of each computer,
on once it is paired; turning it off on one, the laptop in a place it does not
trust for instance, closes the UDP port of ADR-0050 there, and that computer
still reaches the other.

**The window always shows whether this computer is open, and to how many
computers it is connected**, as the owner asked on 2026-12-25: an indicator on
the main screen, which says whether accepting connections is on and how many
paired computers are connected now, in either direction. Where it stands and
how it looks are chosen on drawings, with the step that brings the window.
**Without a local network in common**, the computer that is asked shows a
line of text instead: its key, its addresses and a secret used once that ends
with the two minutes, about a hundred characters, to carry to the other by any
means. It is what the QR code of ADR-0007 holds, for the phone later.

**Either computer forgets the other**, from the menu of that computer in the
window, after a question as for all that removes something, or by `gypaete
computer forget <name>`. Its key leaves the list, and the link closes the
connections that came with it at once: it reads the list for each connection
and is told when it changes. The other computer is then refused and says
that it was forgotten. Forgetting on one side is enough to end the access;
the other side keeps a line to forget as well.

**A paired computer can do what a client can**, its terminals included, since
anything less would be bypassed by typing in a terminal. "Stop everything" in
the icon stops the computer of the icon. Stopping or restarting the daemon of
another computer is asked by name, "on <computer>".

## Consequences

- Pairing needs both computers, the user and one local network, once. No
  typing but a click on each.
- A stranger on the same network during the two minutes can try to pair: they
  are seen in the list, and their code differs. A stranger in the middle has
  one chance in a million per attempt to get the same six digits, and each
  attempt shows on both screens.
- The local network is told, for two minutes, that a Gypaete can be paired
  there and under which key. Apart from that, only a computer that accepts
  connections announces itself, its key and its addresses, for as long as it
  accepts (ADR-0050).
- The key of a computer is a file. A stolen laptop with its disk unlocked is a
  paired computer until the desktop forgets it; the disk of the owner is
  encrypted, as for what ADR-0023 keeps.
- The list of paired computers is the one place where access is granted, and
  it is short enough to read: `gypaete computer list` shows it.
- Each of the two computers is a way into the other: the one that is the
  least guarded sets how well both are guarded. With accepting turned off on the
  laptop while it travels, the laptop still drives the desktop, and nothing
  reaches the laptop.
- The code needs SHA-256, which Gypaete already has, and no other library of
  cryptography.

## Alternatives considered

- **A short code typed on the other computer**, with a PAKE such as SPAKE2 or
  CPace. One computer to confirm on instead of two, and it works without
  showing anything on the second one. A code to type, and a library of
  cryptography to bring in and to trust.
- **The line of text only.** Works on any network. A hundred characters to carry
  between two computers that share no clipboard.
- **The first key that comes during the two minutes is kept** (trust on first
  use). Nothing to compare. Anyone on the network in those two minutes gets
  shell access.
- **Keys exchanged over SSH** (`gypaete pair --ssh desktop`). As safe as SSH,
  and nothing to look at. It needs an SSH server and keys already set up,
  which ADR-0007 did not want to require; it can be added for those who have
  them.
- **A QR code read by a webcam.** What ADR-0007 planned for the phone. Not
  every computer has a camera turned towards the other's screen, and the
  owner asked for pairing without one.
- **Pairing one way only**, the laptop reaching the desktop and nothing
  reaching the laptop, which is what this record first proposed. One way in
  less, and no port open on the laptop where it travels. The owner wants to
  drive each computer from the other.
- **Rights narrower than a client's for a paired computer.** It would read
  better in a list of permissions; a terminal would bypass it.

## References

- [Bluetooth Core Specification](https://www.bluetooth.com/specifications/specs/),
  Secure Simple Pairing, numeric comparison.
- [RFC 6189](https://www.rfc-editor.org/rfc/rfc6189), ZRTP, the short
  authentication string and its commitment.
- [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md).
