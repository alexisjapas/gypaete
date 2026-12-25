# ADR-0050: The daemons of other computers are reached through a program of their own, over iroh, with the client protocol unchanged

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0019](0019-the-daemon-is-replaced-on-request.md)

**In short.** A program of its own, `gypaete-link`, is the only one that
holds iroh and the network. It runs on each computer, and does two things
there: it lets the paired computers in and joins each of their streams to the
socket of the daemon, and it gives each paired computer a socket that looks
like the one of a daemon. Both computers are equal: each works alone, and
each one's window drives the other. The window, the icon and the
command line then speak to another computer as they speak to their own, and
hold one connection per computer. No relay and nothing on the Internet by
default: the two computers find each other on the local network.

## Context

The owner has a laptop and a desktop computer, and is the only user. On
2026-12-24 they asked for heavy work (Rust builds, tests, simulations) to run
on the desktop and light work on the laptop, all seen and driven from one
window: compilation is what limits how many agents they run today. On
2026-12-25 they made it clear that neither computer is the one that drives:
each must stay usable alone, with its own window, and each must start work
on the other, back and forth. They decided on 2026-12-24 that the two computers come before the phone, with
the same connection ([roadmap](../roadmap.md#4-remote-and-android)).

[ADR-0002](0002-daemon-per-machine-with-thin-clients.md) already says that a
desktop client can be connected to several daemons, and
[ADR-0007](0007-iroh-for-remote-transport-and-pairing.md) that the client
protocol runs unchanged over iroh, with keys and no account, disabled by
default. It left open which relay is used.

What the code assumes today, read on 2026-12-25:

- `gypaete-client` is written for a `UnixStream`: the connection, its two
  clones and its shutdown. The framing and the handshake below it are generic
  over `Read + Write`. It has no asynchronous runtime: plain threads, as the
  daemon and the hosts.
- The window holds one `Client`, one list of sessions, one of worktrees, one
  build of the daemon. The icon and every command find the daemon through one
  runtime directory.
- The window sends its whole environment, its `PATH` and directories of its
  own computer with the sessions it asks for.
- The build that [ADR-0019](0019-the-daemon-is-replaced-on-request.md)
  compares is the path, the length and the date of a file: it means nothing
  on another computer.

What was measured on 2026-12-25, on the laptop of the owner (the reference
setup of [performance.md](../performance.md)) while other programs were
compiling, with a trial kept out of `main` (branch `iroh-trial`): two
bridges of iroh 1.7.0 that carry the bytes of the socket unchanged, without
relay and without address lookup, and a client that times a key echoed by
`cat` in a session.

| | p50 | p99 |
|---|---|---|
| A key, straight to the daemon (two runs of 300 that nothing disturbed) | 0.36 and 0.38 ms | 0.62 and 0.86 ms |
| The same key through both bridges, on loopback (three runs) | 0.64 to 0.68 ms | 0.98 to 3.6 ms |
| Through both bridges, 2 ms of round trip added by the kernel (two runs) | 2.7 and 2.8 ms | 3.3 and 3.5 ms |
| Through both bridges, 30 ms of round trip added (two runs) | 30.9 ms | 31.6 and 31.9 ms |

A key costs one round trip of the network and nothing more: a client already
has a frame asked for when it types
([ADR-0015](0015-clients-pull-grid-updates.md)). The rest of the measurements
are under Consequences.

## Decision

**`gypaete-link` is a program of its own**, as the icon is
([ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)).
It is the only program of Gypaete with iroh, with an asynchronous runtime
(tokio, which iroh needs) and with a socket on the network. The daemon, the
hosts, the window and `gypaete` do not change their transport.

**On each computer, the link accepts.** It binds one UDP port, the same one each
time so that a firewall needs one rule. It lets in the computers that were
paired with it, by their key, and refuses every other key
([ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)). Each
stream of a connection is joined to the socket of the daemon. Its first
message to the daemon, after the handshake, says which paired computer the
connection comes from, so that the daemon can say it in its log and in what
it lists of its clients. A computer whose user turned accepting off
([ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md))
binds nothing that the network can reach, and can still reach the others.

**On each computer, the link also dials.** It gives each paired computer a
socket in the runtime directory, `computers/<name>/daemon.sock`. A client
connects to it as to a daemon. The link dials when the first client
connects, keeps one QUIC connection per computer and one stream per client
connection, and hangs up on the clients of a computer when its connection is
lost: they see a daemon that is gone, as today. It starts no daemon on the
other computer; the link there does, as a client does when it finds none.

**The window holds one connection per computer**: its own daemon, and each
paired computer through the link. What it lists of each is kept apart and
named by its computer
([ADR-0052](0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md)).
It sends another computer no environment, no `PATH` and no directory of its
own: the daemon there uses its own, and names repositories by their names.

**Nothing leaves the local network by default.** No relay and no address
lookup on the Internet. On the local network the computers find each other by
mDNS, and the link keeps the last addresses that worked. Reaching a computer
from another network, through a relay of the owner's or through the public
relays of number 0, is a setting that is off, and is decided in the step
that brings it.

**A connection that is lost is tried again on an event**: when the link
hears the computer on the local network, when the network of this computer
changes, and when the user clicks on a computer that does not answer. A
computer whose connection is lost is shown in its last known state, grayed,
as the owner decided on 2026-12-24.

**The handshake stays what it is**, on each connection: the client and the
daemon agree on a version of the protocol, and a request that a daemon does
not know is answered "unsupported". A window that gets that answer from
another computer says that the Gypaete there is too old for it, and offers
it no more. The comparison of builds of ADR-0019 is made for the daemon of
this computer only. Another computer is shown with the version its daemon
gives, and "Restart" there replaces its daemon by the build that is
installed on that computer, which its link starts; never by the build of the
window, which is not there. The protocol of the link itself is named in the
ALPN of iroh, `gypaete/link/1`; another version is another name, and both
can be offered.

**The link starts with the session of the user** on every computer that is
paired, from an entry of the desktop's autostart that is written at the first
pairing: the other computer must reach this one when no window was opened
here. A window that finds it missing starts it, as it starts the icon.

## Consequences

- The client protocol is exercised on the network without a second
  implementation, which is what ADR-0002 wanted. A feature that works on one
  computer works on the other, less what a daemon of another build does not
  know.
- A key typed into the desktop from the laptop costs one round trip of the
  network plus about 0.3 ms of the two bridges (table above). With 2 ms of
  round trip, that is 2.7 ms at the median, above the budget of 2 ms of
  [performance.md](../performance.md), which is for one computer and cannot
  hold across a network. Between the two computers of the owner, both on
  Wi-Fi, a key took 9 ms at the median and 122 to 134 ms at the 99th
  percentile, the spread of the Wi-Fi, which `ping` shows as well. A key to
  another computer is still to get a budget of its own.
- A cut of the network of up to 20 seconds does not end the connection: QUIC
  waits, and the screen comes back 0.9 s after a cut of 10 s
  ended and 3.5 s after one of 20 s, because QUIC tries less often as a cut
  lasts. After 30 seconds without an answer the connection is given up, and
  the window grays the computer. A connection that was being tried during
  such a cut took 15 s to succeed, 5 s after the network came back: hence
  trying again on an event rather than from an attempt that waits. Measured
  on one computer, with the kernel dropping every packet in a network of
  its own.
- A laptop that sleeps: a client side frozen for 60 s (`SIGSTOP`, which lets
  time run) found its connection lost as it woke, and had its screen again
  5 ms later; frozen for 10 s, it went on as if nothing happened. A real
  sleep stops the clock that QUIC counts with: between the two computers,
  after a sleep of 1 and of 5 minutes, the screen came back 36 s after the
  wake, once the old connection timed out, whereas a new connection took
  2.9 s once the Wi-Fi was back. Dialing again when the network of this
  computer changes, as decided above, is what makes it short.
- The link weighs. With iroh, the trial program is 13.0 MB once stripped,
  against 0.9 MB for the same program without the bridges, which is 276
  crates more (336 against 60). Starting it to do nothing costs 0.6 ms
  more (2.04 against 1.44 ms, 500 starts, twice): that is why
  it is not in `gypaete`, which every hook of an agent starts and which
  takes 1.6 ms a hook today. A clean release build of the trial took 209
  and 166 s, against 14 s twice without iroh, while other builds ran (load
  average about 24).
- The link is not idle when idle. Connected and with nothing to carry, each
  bridge took 4.3 and 4.6 ms of processor time per minute and woke up about
  three times a second, iroh sending a keep-alive every 5 seconds among
  others. Each held 14.5 to 14.7 MB of resident memory and 3 threads. This
  is outside the rule that nothing wakes up on a timer, as the fetches of
  ADR-0035 are, and only while a computer is connected.
- One more hop on each side, and one more program to keep running. A link
  that crashes cuts the other computers off, not the sessions, which keep
  running where they are.
- The daemon learns that a client comes from another computer only from the
  link, which it trusts as a process of the same user.
- Each computer has a UDP port open on the network it is on, the laptop in a
  café as well, and announces itself there by mDNS under its key: a stranger
  on that network learns that a Gypaete is there, and can reach it no further.
  Turning accepting off on a computer closes both. A key that is
  not paired gets through the handshake of QUIC and is then closed, before
  any byte reaches the daemon: seen in the trial. Whether iroh can refuse it
  before the handshake was not looked into. Its firewall needs a rule; on
  NixOS a line of its configuration, on each computer.
- Away from the local network nothing works until a relay is chosen. That is
  the price of using nothing on the Internet by default.

## Alternatives considered

- **iroh in the daemon and in `gypaete-client`.** One hop less on each side,
  and no program to start. tokio and 276 crates would go into `gypaete`, which
  every hook starts (0.6 ms more for each start, measured above), and into
  the window; an asynchronous runtime would come into processes that are made
  of plain threads; the client library would need a transport of its own
  beside the socket. Kept for later if the hop is ever what costs.
- **The daemon of the window's computer reaches the others, and passes
  everything on.** Clients would keep one connection and know nothing of
  computers. Every frame would cross two daemons, the local daemon would have
  to know every request of every other one, and nothing of the desktop could
  be seen while the daemon of the laptop is down.
- **A tunnel of the socket by SSH** (`ssh -L` between two Unix sockets).
  Nothing to write for the transport, and it works today. It needs an SSH
  server on the desktop, runs over TCP, does not survive a change of address
  of the laptop, and is started again by hand. ADR-0007 already set SSH
  aside. It remains a way to try the window on two daemons before the link
  exists.
- **A VPN the owner manages** (WireGuard, Tailscale) and a TCP socket of the
  daemon. Set aside by ADR-0007 as the default; the link works across one
  as it does on a local network.
- **The public relays of number 0 by default.** Reaching the desktop from
  anywhere at once. Who connects to whom, and when, would be seen by a
  third party; the owner did not want them for the trial.
- **Moving the builds instead of the worktrees** (Nix remote builders,
  `sccache-dist`). Nothing to write in Gypaete. It covers compilation only,
  not tests and simulations, sends the sources at every build, and the
  owner chose worktrees on the desktop.

## References

- [iroh 1.7.0](https://crates.io/crates/iroh/1.7.0) on crates.io, read on
  2026-12-25: `Endpoint::builder(presets::Minimal)` sets no relay and no
  address lookup; the keep-alive is 5 s and a connection is given up after
  30 s without an answer (`HEARTBEAT_INTERVAL` in `src/socket.rs`,
  `max_idle_timeout` in `noq-proto` 1.7.0). mDNS is in a crate of its own,
  `iroh-mdns-address-lookup` 0.6.1, which was not tried.
- The trial, on branch `iroh-trial`: `prototypes/iroh-trial`, with the
  commands for the two computers.
- [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
  [ADR-0052](0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md),
  [ADR-0053](0053-each-computer-merges-into-its-own-main-branch.md).
