# ADR-0068: Computers reach each other from anywhere through relays of a list, the public ones of iroh first

- Status: Proposed
- Date: 2026-12-31
- Refines: [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md) and
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)

**In short.** Paired computers, and the phone later, reach each other from any
network, with nothing to install and no account. They meet at a relay, talk
directly when the networks allow it, and through the relay otherwise. The
relays are a list: the free public ones of number 0, who make iroh, for now;
one of the owner's, put first, later. A relay cannot read what goes through
it. It sees which addresses connect, when, and how much.

## Context

Today a computer is only reached on its own local network: the link is built
without a relay (ADR-0050 left the choice to "the step that brings it"). The
owner said on 2026-12-31 that they want absolutely to reach their computers
from outside their home, from a computer or a phone, and that it has to be
simple. They chose the public relays to begin with, and want this to change
later.

What iroh says, read in its documentation on 2026-12-31:

- A direct connection succeeds in roughly nine network configurations out of
  ten; the relay carries the encrypted traffic otherwise.
- The public relays are free and need no account. They are "suitable for
  development and hobby use only": the traffic is limited, nothing is
  guaranteed, and only the latest stable iroh is supported.
- They see the addresses of both ends, the times and the amount of data, and
  cannot read the content.

A paired computer can do all that its user can do there (ADR-0051).

## Decision

**A computer can be reached from anywhere when its user says so.** Pairing
asks it once, "Reach each other from anywhere", with yes chosen beforehand and
what a relay sees said in one sentence. Computers that are paired already are
asked once. It is a setting of each computer, on the page "Computers". When it
is off, nothing changes from today: no relay is contacted. "Offline" and not
letting the others in cut the relay as they cut the local network.

**The relays are a list, in order**, kept by each computer and told to those it
is paired with, at the pairing and whenever it changes. It holds the public
relays at first. Another address can be put in, before them or in their place.
The protocol of Gypaete says nothing of who runs a relay, so that moving to one
of the owner's is a setting and not a new version.

**The local network and direct connections come first.** The relay is what is
left when they fail, and a connection that began through it moves to a direct
path when one is found. The page "Computers" says "directly" or "through a
relay".

**Nothing is published.** The directory of iroh, which tells the relay of a key
to whoever asks, stays off: paired computers tell each other.

**Who comes in does not change.** The keys of the paired computers, and no
other, are let in, before a byte reaches the daemon. That a computer can be
reached through a relay gives no right.

**The phone will use the same**: a key of its own, paired once with a QR code
that holds what the line of ADR-0051 holds and the relays. It drives and is not
driven. It is forgotten from any paired computer, and its application is
locked by what locks the phone.

## Consequences

- One pairing, and the same behaviour at home and away.
- Number 0 learns the addresses of the computers of the user, when they are
  connected and how much they exchange, for as long as the setting is on: a
  computer that can be reached keeps a connection to its relay.
- A computer that is on the Internet through a relay can be knocked at by
  whoever has its public key. It is refused, as today on the local network;
  such attempts have to cost little.
- The public relays can be slow, stop or refuse an iroh that is too old.
  Away from home nothing then works until another relay is in the list. At
  home nothing changes.
- Keeping up with the versions of iroh becomes necessary, and not only wise.
- The keep-alive of the relay adds to what the link costs when idle, and to
  the battery of a laptop. It has to be measured before it is on by default.

To be checked in the first step, before the rest is built: that a paired
computer is found again through the list when both have changed networks, with
the directory off; how long it takes; what a key costs through a relay; what
it costs when idle.

## What comes later

A relay on a small computer of the owner's that is always on, which lets in
their own keys only, first in the list, with the public ones behind it. It has
to be reachable from the Internet, which is to be studied then: a port opened
on the router, a tunnel, or a small rented server.

## Alternatives considered

- **A relay of the owner's at once.** Nobody else would see anything. It needs
  a computer that is always on and reachable from the Internet, which the
  owner does not have ready, and it is not simple for friends.
- **Tailscale or WireGuard.** They work today. An account or a configuration,
  and an application more on each device: not simple enough as the only way.
  They stay possible, below Gypaete.
- **The paid relays of number 0.** More traffic, and an account. Another entry of the
  list, if the public ones are too slow.
- **The directory of iroh.** It finds a computer whose relay changed without
  having been told. Whoever has a public key could then ask where it is.
- **Everything through a relay, never directly.** Simpler, slower, and all of
  the traffic at somebody else's.

## References

- iroh: [public relays](https://docs.iroh.computer/iroh-services/relays/public),
  [relays](https://docs.iroh.computer/concepts/relays),
  [NAT traversal](https://docs.iroh.computer/concepts/holepunching),
  read on 2026-12-31
- iroh: [running a relay](https://docs.iroh.computer/iroh-services/relays/self-hosted),
  maintained by its community
