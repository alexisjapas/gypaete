# ADR-0067: Two computers of one network see each other while the page "Computers" is shown on both, and a click on one asks the other to pair

- Status: Accepted
- Date: 2026-12-26
- Refines: [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
  [ADR-0062](0062-the-computers-are-kept-on-a-page-of-the-window.md)
- Note: replaces, on a local network, the two minutes asked for with "Pair a
  computer" of ADR-0051

**In short.** The page "Computers" lists by itself the computers of the
network that are not paired with this one and that show the same page. A
click on one asks it to pair: it shows who asks, both show the six digits,
and the user says on both that they are the same. Nothing to start first and
no line to carry. A computer whose page is not shown is not seen and cannot
be asked. The line of text stays for two computers without a network in
common. The six digits and the yes on both are unchanged.

## Context

On 2026-12-26 the owner asked for the computers within reach to be found by
themselves, above all on a local network: click on one, and compare the
digits then, rather than carry a line from one to the other.

Today ([ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
[ADR-0062](0062-the-computers-are-kept-on-a-page-of-the-window.md)) a computer
is listed on the other only during the two minutes that follow "Pair a
computer" on it. A pairing nobody asked for there is refused. A computer
paired with nobody opens no known port and does not announce itself.

The pairing is worth protecting: a paired computer can type in every
terminal of the other. What protects it on a local network is the six
digits. The secret of the line does not: ADR-0062 already has it announced to
the whole network.

The owner could not pair their two computers that day. Tried since, with the
build of that day, two links in two networks of their own on one computer,
each behind a firewall that lets mDNS in and may close UDP port 7393:

| Port 7393 closed on | Seen in the list | Pairing |
|---|---|---|
| neither | after 5 s | works |
| the computer that is called | after 5 s | no answer for 15 s, then fails |
| the computer that calls | after 5 s | works |
| both | after 5 s | no answer for 15 s, then fails |

A computer can then be seen and not be reached, and the message of today does
not say what to do about it.

## Decision

**A computer is seen while its page "Computers" is shown**, and it is *Open*
([ADR-0062](0062-the-computers-are-kept-on-a-page-of-the-window.md)). It
then binds its port, announces its key, its addresses and its name on the
local network, and can be asked to pair. When the page is left or the window
closes, it stops. *Closed*, it is not seen and cannot be asked, but lists the
others and can ask them. *Offline*, it does neither. The page says which.

**The page lists the others by itself**, under the paired ones:

```text
  On this network
  ┌───────────────────────────────────────────────┐
  │ laptop                                 [Pair] │
  └───────────────────────────────────────────────┘
  The others see this computer as dcool while this page is shown.
  One is missing? Open its page "Computers".
  [Not on the same network?]
```

**A click asks the other one**, whose page shows, in the place of its list:

```text
  ┌───────────────────────────────────────────────┐
  │ A computer called laptop asks to be paired    │
  │ with this one. Its screen must show this code:│
  │                    482 913                    │
  │ Refuse if you are not pairing it right now.   │
  │                         [Refuse] [Same code]  │
  └───────────────────────────────────────────────┘
```

The one that asks shows the same code and the same question. As in ADR-0051,
nothing is kept without a yes on both, and two minutes end it.

**A request cannot be used to bother the user.** It shows on that page only:
no notification, nothing in the icon, no window brought to the front. There
is one at a time, and the others are told that the computer is busy. A
computer that was refused is not heard again until the page is opened again.
After three requests that ended without a yes, no computer is, and the page
says so: a stranger can make a new key for each request. No key of the
keyboard says yes.

**Nothing replaces the secret of the line**, since on a local network it
protected nothing. A request without a line has a protocol name of its own,
`gypaete/pair/2`, so that the line keeps its rule: a wrong secret ends the
pairing it was shown for, and a request from the list neither uses it up nor
gets in with it.

**The line moves behind "Not on the same network?"**, which shows a line for
two minutes or takes the one of the other computer. `gypaete pair` and
`gypaete pair with` do not change.

**A computer that is seen and does not answer** is said to be probably behind
its firewall, with the port to open and how, on NixOS, with ufw and with
firewalld; and that pairing may work from the other one, whose calls go out.
The same is said of a paired computer.

**With a computer of the build before**: it does not list this one, whose
announcement it does not know, except while this one shows a line. This one
lists it as before, during its two minutes. No one is let in who was not.

## Consequences

- Pairing takes the page opened on both, one click, and a yes on each. The
  user has to be in front of both for the digits in any case.
- A stranger on the same network learns, while the page is shown, that a
  Gypaete is there, its name and its key, and can ask to pair. A paired
  computer that is Open already announces its key all the time (ADR-0050).
- The name is chosen by the computer that asks: a stranger can call itself
  "laptop". Only the digits tell. A stranger between the two has one chance in
  a million per request, three requests at most each time the page is opened.
- A stranger can use up the three requests: opening the page again is what
  gives them back, or the line.
- A page left shown keeps the computer seen for as long.
- Between the two computers one open port is enough to pair, from the one
  that is closed. To reach each other at any time, both have to be open.
- A computer stays listed some twenty seconds after its page is left; clicked
  meanwhile, it says that it takes no request, or does not answer.
- Opening the page starts the link, which was started only by a pairing or
  for paired computers.
- Clicked on both at once, or on the second while the first calls in vain, the
  two computers pair once.

## Alternatives considered

- **Seen all the time while Open.** Nothing to open on the other computer: it
  shows the request wherever the user is. Each user of Gypaete, those with one
  computer included, would have a port open and their name announced in every
  café, where ADR-0007 has the remote off by default. A request would need a
  notification, which anybody on the network could send. The user goes to the
  other computer in any case, to compare the digits.
- **A setting to be seen all the time**, off at first. The same for those who
  want it, and one more state to explain beside Open, Closed and Offline. It
  can be added later without changing the rest.
- **Typing the digits on the computer that is asked.** Nobody says yes without
  having seen the other screen. The one that asks has to be told yes all the
  same, or a stranger between the two is kept by it: more to do, and two
  different gestures.
- **The computer that is asked calls back**, when it hears by mDNS that it is
  wanted and its firewall is closed. Pairing would work with one port open,
  whichever is clicked. Both ports closed, the two would be paired and then not
  reach each other; and a click from the other side does as much.

## References

- [ADR-0007](0007-iroh-for-remote-transport-and-pairing.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md),
  [ADR-0062](0062-the-computers-are-kept-on-a-page-of-the-window.md).
