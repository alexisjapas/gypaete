# ADR-0066: Another network is reached through a relay the user chooses, and a phone is paired by a QR code that names it

- Status: Superseded by [ADR-0068](0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md)
- Date: 2026-12-26
- Refines: [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)

**In short.** "From another network" is a setting of each computer, off by
default, with two ways to turn it on: a relay of the user's own, or the
public relays of number 0. Nothing is chosen for the user, and the page says
what each one sees. Number 0's directory of addresses is never used. For the
owner, a relay of their own on a small VPS is recommended. A phone is paired
by a QR code that carries the key of the computer, where to reach it, its
relay and a secret; the user says yes once, on the computer.

## Context

[ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)
left the relay to the step that brings another network. The phone needs it:
the exit criterion of milestone 4 is to unblock an agent away from home.

**What a relay does.** Two devices behind routers cannot call each other.
Each one holds a connection to a relay, through which they first meet; they
then try to open a direct path, and what cannot go direct goes through the
relay, encrypted from end to end
([NAT traversal](https://docs.iroh.computer/concepts/nat-traversal)). Number 0
says that about 9 network configurations in 10 allow a direct path, and names
some cellular networks among those that do not. That was not measured here.

**What a relay sees**, whoever runs it: the address on the Internet and the
public key of each device, when it is connected, which key it talks to, and
how much. Never the content. A device with a relay stays connected to it as
long as its link runs, so the relay also knows when each computer is on.

**The public relays of number 0**, read on 2026-12-26: free, without an
account, in the United States, Europe and Asia. Number 0 says they are for
"development and hobby use only", without guarantee of uptime, slowed down
at a rate it does not publish, that only the latest stable iroh is supported,
and recommends against them "for sensitive or confidential data"
([public relays](https://docs.iroh.computer/iroh-services/relays/public),
[rate limiting](https://docs.iroh.computer/relays/rate-limiting)). How long it
keeps what it sees was not found in
[what it publishes](https://www.iroh.computer/legal). The defaults of iroh
(`presets::N0`) also publish the relay of each key in a directory of number 0,
`dns.iroh.link`, that whoever has the key can ask.

**An open port without a relay** needs an address that can be called. In
France, Orange shares IPv4 addresses between subscribers by default since
January 2025, as the other operators did before it, with an option to leave
that ([MacGeneration](https://www.macg.co/ailleurs/2025/01/orange-partage-son-tour-par-defaut-les-ipv4-pour-les-abonnes-adsl-et-fibre-148513)).

**Tried on 2026-12-26**, with iroh and iroh-relay 1.7.0, the version of the
workspace, in one throwaway program on one computer without any network:

| | Result |
|---|---|
| Dialing with the key and the relay only, no directory | connected; direct within 2 s |
| The relay stops, the connection is direct | still answers 36 s later |
| The relay stops, everything went through it | the connection ends after 30 s |
| A new connection to a known address, the relay stopped | works |
| A new connection by the relay only, the relay stopped | fails after 30 s |
| Dialing with a known address only | the relay carries nothing |
| Dialing with a known address and the relay | the relay carries the start of it |
| Dialing with two relays, the other computer on one of them | connected |
| A relay with a token, a device without it | refused, "not authorized" |

There was no router between the two, so it says nothing of how often a direct
path opens, nor of delays through a real relay.

## The three ways

| | Public relays of number 0 | A relay of the user's own, on a VPS | No relay, an open port |
|---|---|---|---|
| Who sees who connects, when and from where | number 0, the company behind iroh | the user; the host of the VPS sees addresses and volume | nobody but the Internet providers |
| Who reads the content | nobody | nobody | nobody |
| Costs | nothing | a VPS, from €5.99 a month without VAT at [Hetzner](https://www.hetzner.com/cloud/cost-optimized) on 2026-12-26 (shown as not available that day), and a domain name; nothing more if a VPS is there already | nothing |
| What the user does | one click on each computer | install the relay, point a name at it, open TCP 443 and UDP 7842, copy its address and token to each computer, keep it up to date | a rule on the router and on the firewall, a name that follows the address of the home; ask the provider for an address that is not shared |
| Reaches the computer at home | yes | yes | yes, if its address can be called |
| Reaches the laptop elsewhere | yes | yes | no |
| Works where only web traffic gets out | yes | yes | no |
| When it is down | see below; nothing to do but wait | see below; the user repairs it | the home is offline anyway |

**When a relay is down**, direct connections go on, the local network works as
today, and a new connection from elsewhere works only if the last known
address still does. What went through the relay is cut after 30 seconds. No
session is lost: they run on their computer.

**The relay at home** instead of on a VPS costs no server, but needs what the
open port needs, with two ports and a certificate more. It adds only the
laptop elsewhere and the networks that let only web traffic out.

## Decision

**"From another network" is a setting of each computer**, on the page
"Computers", off by default: *Off*, *A relay of yours* with its address and
its token, or *The public relays of number 0*. Neither is preselected.
Beside the public ones, the page says: "Free. Number 0 sees when your
computers are on, their addresses on the Internet and which ones talk to each
other, not what they say." It is turned on on each computer that is to be
reached or to reach. *Offline* (ADR-0062) also leaves the relay.

**The directory of number 0 is never used**, nor any other. Two devices give
each other their relay when they are paired and each time they connect, and
keep it beside the addresses. With the public relays, all four are tried.

**The local network stays local.** A computer that is heard there is dialed
at its address only. The relay is used for one that is not heard.

**A relay of the user's own lets in only who has its token.** Gypaete gives
the configuration to copy, and no service: it runs `iroh-relay`, the program
of number 0. That configuration turns on the discovery of addresses
(`enable_quic_addr_discovery`), which is off by default, is missing from the
[example of the documentation](https://docs.iroh.computer/iroh-services/relays/self-hosted),
and is how a device learns its address for a direct path.

**The open port is not a choice of the page.** It can be added later without
undoing anything.

**A phone is paired by a QR code.** "Pair a phone" shows, for two minutes, a
code with what the line of ADR-0051 has, plus the relay and its token. The
phone reads it, connects and gives the secret. The computer then asks once:
"Pair Pixel? It shows 482 913", with the six digits of ADR-0051, which the
phone shows too. The yes is given on the computer only.

| | Two computers (ADR-0051) | A phone |
|---|---|---|
| How they find each other | the local network, or a line to paste | the camera |
| What proves who is there | the user compares six digits | the key is read from the screen; the secret shows that the phone saw it |
| Yes is said | on both | on the computer |
| Away from the local network | by carrying the line | the same code, if a relay is on |
| Who reaches whom | both ways | the phone reaches the computer |

The digits are there for one case: someone else who photographed the screen
and was faster. The phone of the user then shows no digits.

**The secret of a QR code is never announced on the local network**, unlike
the one of a computer that waits for another (ADR-0062), since here the
secret is what protects.

A paired phone is listed, disconnected and forgotten as a computer is, and
can do what a client can. Without a relay, the code still pairs a phone on
the same network, which then works on that network only.

## Consequences

- Nothing changes for who leaves the setting off.
- Two choices cost little more than one: both are a list of relays given to
  iroh.
- With a relay on, a computer is never quiet: iroh pings its relay every 15
  seconds and checks the network every 20 to 26 seconds. What it costs a
  battery is to be measured when it is built.
- With the public relays, a Gypaete left too long on an old iroh may stop
  connecting from elsewhere, on a day number 0 chooses.
- A relay of one's own is a server to keep up to date. iroh had four minor
  versions between 20 October and 10 December 2026; only the latest one gets
  corrections ([policy](https://docs.iroh.computer/about/release-policy)). The
  nixpkgs of the workspace has no NixOS module for it.
- The token of a relay is in the QR code and in each paired device. Who has
  it can use the relay, and enters no computer. After a phone is lost, it is
  forgotten on each computer, which ends its access at once, and the token is
  changed.
- A device that was away while the relay changed finds the others again on
  the local network, or by a new pairing.
- The code is about 220 characters with a relay, a square of 53 or 61 modules
  a side according to its error correction. Whether a phone reads it well
  from a terminal is to be tried.
- To verify with a real phone before it is called done: how often the path is
  direct on a mobile network, the delay of a key through the relay, and a
  change from Wi-Fi to mobile data.

## Alternatives considered

- **The public relays as the default.** Everything works at once, as
  ADR-0007 wanted. A third party would learn when the user works without
  having been asked, and number 0 does not want products to rest on them.
- **The user's own relay only.** Nobody else sees anything. Whoever has no
  server could never use the phone outside.
- **No relay at all.** Nothing to trust and nothing to pay. It fails behind a
  shared address, and never reaches the laptop elsewhere. A VPN of the user
  already gives the same, and the link works across one (ADR-0050).
- **Opening the port of the router automatically** (UPnP), which iroh can do.
  It changes the router without the user seeing it, and does nothing against
  a shared address.
- **A paid relay of number 0**, [$19 a month](https://www.iroh.computer/pricing).
  Not slowed down as much, with support. It needs an account, which ADR-0007
  excludes, and number 0 sees the same. Its address could still be typed in if
  it is set to need no key.
- **A relay run by the project.** Excluded by ADR-0007.
- **A QR code without a question on the computer.** One click less. A
  photograph of the screen would then be enough to get a shell.
- **The same digits accepted on both, for the phone too.** One rule for all.
  The second yes protects nothing more, since the phone read the key from the
  screen.

## References

- iroh 1.7.0 and iroh-relay 1.7.0, read on 2026-12-26:
  `iroh/src/endpoint/presets.rs`, `iroh/src/socket.rs`,
  `iroh/src/socket/transports/relay/actor.rs`, `iroh-relay/src/main.rs` and
  its [README](https://github.com/n0-computer/iroh/tree/main/iroh-relay), for
  the tokens.
- [What iroh does on a network](https://docs.iroh.computer/configuring-networks)
  and [security and privacy](https://docs.iroh.computer/concepts/security-privacy).
- [ADR-0062](0062-the-computers-are-kept-on-a-page-of-the-window.md), the page
  and what is announced on the local network.
