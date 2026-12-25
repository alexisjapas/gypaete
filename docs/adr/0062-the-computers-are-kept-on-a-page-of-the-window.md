# ADR-0062: The computers are kept on a page of the window, where one is disconnected without being forgotten and this one goes offline

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)

**In short.** A click on the indicator under the list opens the page
"Computers", in the place of the terminal, as the settings are. All that is
done with the other computers is done there, without a terminal: pairing,
in both directions; forgetting; whether this computer is *open*, *closed* or
*offline*; and *disconnecting* one paired computer, which refuses it until
the user connects it again, without pairing the two again. There is no
"block" apart from that: a disconnected computer is refused.

## Context

On 2026-12-25, about to try the window between their two computers, the
owner said that what is basic is missing from the window: connecting,
disconnecting, blocking, going offline. Everything but the indicator is in a
terminal today: `gypaete pair`, `gypaete pair with <line>`, `gypaete computer
list`, `forget` and `accept on|off`.

[ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md) already
has, for the window: "Pair a computer" and "Pair with a computer", with the
list of the computers that announce themselves on the local network; the six
digits accepted on both; forgetting from the menu of a computer, after a
question; accepting turned on and off. It leaves where these are, and how
they look, to drawings made with the step that brings them, which is step 3
of the two computers in the [roadmap](../roadmap.md).

What exists between two paired computers, read in the code that day:

- **Forget** removes the key of the other computer. Its connections end at
  once, it is refused from then on, and only a new pairing, in front of both
  computers, brings it back. It is already a block, and one for good.
- **Accepting off** lets no computer in, and this one still reaches the
  others and listens for them on the local network. It is not being offline.
- Nothing ends the connections to one computer for a while. A connection
  that is ended is made again on the next event, by either computer: the
  window of the other one reaches this one as soon as it hears it on the
  network, or as soon as this one connects to it. Ending connections
  without refusing them would last seconds.

## Decision

**The indicator opens the page.** It is always under the list, also when no
computer is paired, and says one of: "Open · 1 of 2 connected", "Closed · …",
"Offline", "No computer paired". A click on it, or on its dot in a folded
list, opens the page "Computers" in the place of the terminal. The page has
the shape of the settings: groups, each a title and a box, a line for each
thing.

```text
┌ list ──────────────┐┌─────────────────────────────────────────────────────┐
│ gypaete            ││  Computers                                          │
│   main             ││                                                     │
│   review-in-words  ││  This computer, dcool                               │
│ desktop/gypaete    ││  ┌───────────────────────────────────────────────┐  │
│   heavy-build      ││  │ Others come in       (Open) (Closed) (Offline)│  │
│                    ││  │ The paired computers come in, and this one    │  │
│                    ││  │ reaches them.                                 │  │
│                    ││  └───────────────────────────────────────────────┘  │
│                    ││                                                     │
│                    ││  Paired with it                                     │
│                    ││  ┌───────────────────────────────────────────────┐  │
│                    ││  │ ● desktop  Connected                       ⋯  │  │
│                    ││  │ ○ old      Disconnected here     [Connect] ⋯  │  │
│                    ││  │ ○ tower    Does not answer                 ⋯  │  │
│                    ││  └───────────────────────────────────────────────┘  │
│                    ││  [Pair a computer]  [Pair with a computer]          │
│ ● Open · 1 of 3 connected                                               │
│ + Settings     ◐   ││  [Done]  Esc closes this too                        │
└────────────────────┘└─────────────────────────────────────────────────────┘
```

The line under the chips says what the chosen one does, in the words of the
list below. The three chips are one choice, as the frame of the window is in
the settings: one of them is always the chosen one.

**This computer is one of three**, chosen on the page, or by `gypaete
computer accept on|off` and `gypaete computer offline on|off`:

- *Open*: the paired computers come in, and this one reaches them. It is
  what ADR-0051 calls accepting, and the default.
- *Closed*: none comes in; this one still reaches them, and listens for them
  on the local network. It is accepting turned off, as in ADR-0051.
- *Offline*: no connection either way. The link closes every connection,
  binds no port, and sends and listens to nothing on the network; the other
  computers are grayed, as when they do not answer, and say "Offline". Pairing
  waits until it is left. It is kept until the user leaves it, also when the
  computer starts again; leaving it goes back to open or closed, whichever
  is chosen.

**A paired computer is disconnected from its menu** (`⋯` on its line), or
by `gypaete computer disconnect <name>`. Its connections end at once, in
both directions; it is refused as a computer that is not paired is, and
told that it was disconnected rather than forgotten; this one does not dial
it. That is what blocking is, and there is nothing else to block with. It
lasts until "Connect" on its line, or `gypaete computer connect <name>`,
which dials it at once. Its worktrees stay in the list, grayed, and a click
on one says "Disconnected here" rather than trying it.

The menu of a computer has "Disconnect" or "Connect", and "Forget…", which
asks first, as everything that removes something does:

```text
  ┌───────────────────────────────────────────────────────────┐
  │ Forget desktop?                                           │
  │ It is refused from now on, and its connections end. Only  │
  │ a new pairing, in front of both computers, brings it back.│
  │ desktop still lists this computer until it forgets it too.│
  │ To refuse it for a while, disconnect it instead.          │
  │                          [Keep it]  [Forget computer]     │
  └───────────────────────────────────────────────────────────┘
```

How the four differ, as the page says it in the line of each:

| | Ends with | Who is refused | Undone by |
|---|---|---|---|
| Closed | this computer | every computer that comes in; this one still reaches them | Open |
| Offline | this computer | everything, both ways; nothing on the network | Open or Closed |
| Disconnect | one computer | that one, both ways | Connect, on this computer |
| Forget | one computer | that one, for good | a new pairing, on both |

The other computer says which it is: "dcool disconnected this computer",
"dcool forgot this computer", "dcool is offline" when it went so while
connected, "does not answer" otherwise. It can do nothing about the first two
but forget dcool in its turn.

**Pairing happens in the page**, in a box that takes the place of its two
buttons until it ends, on each computer:

```text
On the computer that is asked                 On the other one
┌─────────────────────────────────────────┐   ┌─────────────────────────────────────┐
│ On the other computer, click "Pair with │   │ Waiting to be paired on this        │
│ a computer" and choose dcool. This      │   │ network:                            │
│ lasts two minutes.                      │   │   dcool                    [Pair]   │
│ Not on the same network? Type there:    │   │ Or paste the line it shows:         │
│ gypaete pair with gypaete-pair:…[Copy]  │   │ [____________________________][Pair]│
│                               [Cancel]  │   │                           [Cancel]  │
└─────────────────────────────────────────┘   └─────────────────────────────────────┘
then, on both
┌─────────────────────────────────────────────────────┐
│ The other computer is laptop. Both screens show a   │
│ code:                                               │
│                     482 913                         │
│ Is it the same on both?   [Not the same] [Same code]│
└─────────────────────────────────────────────────────┘
then "Paired with laptop." or "Not paired: <why>."
```

The computer that is asked announces on the local network, for the two
minutes, the line it shows, as user data of its mDNS announcement. The list
on the other one is made of what it hears so, and choosing one joins it with
that line: the pairing of ADR-0051 is unchanged after that.

**Two faults are fixed with it**, as their decisions meant:

- The autostart entry of ADR-0050 was never written: a client that starts the
  link always gives it `GYPAETE_RUNTIME_DIR`, which the link took for a trial.
  It now tells a trial by its directories, not by the variable: when they are
  the user's, it writes the entry at each pairing and each time it starts
  paired, so that the computers paired before have one. The entry runs the
  `gypaete-link` of the `PATH`, as the `PATH` names it, so that it survives an
  update; without one, the program that writes it. An entry that runs
  another program is written again, unless the user turned it off, so that
  it follows the build that runs.
- Restarting Gypaete did not replace the link: it ran the build it started
  with, in one case a build of a worktree removed since, and nothing said
  so. The link now says its build, as the daemon does
  ([ADR-0019](0019-the-daemon-is-replaced-on-request.md)). Restarting the
  daemon, from the icon, the window or `gypaete daemon restart`, also
  replaces a link of another build by the one beside the program that
  restarts. The connections to the other computers end for a moment and are
  made again as after a loss. The page says when the link is another build
  than the window, with "Restart the link".

**Built while this is decided**, since ADR-0051 decided it already: the
indicator and the page, Open and Closed, pairing in both directions with the
list of the local network, forgetting after the question, and the two
faults. *Offline*, and disconnecting and connecting a computer, wait for this
decision: until then the page has neither the third chip nor those two
choices in the menu.

## Consequences

- No terminal is needed to pair, forget, close, go offline, disconnect or
  connect. The command line keeps all of it.
- Two more states in `computers.json`: `offline` for this computer, and
  `disconnected` for each paired computer. A link of the build before reads
  neither: it lets a disconnected computer in, and is not offline. The link
  is replaced on restart, which is what makes that short.
- A disconnected computer still has the key of this one, and this one still
  has its key: forgetting is still what to do with a computer that is lost or
  given away.
- The local network hears the line of a computer that is asked to pair, for
  two minutes. The secret of the line then only keeps out those who are not
  on that network; the six digits are what protects the pairing, as ADR-0051
  says.
- The indicator is there for a user with one computer too, as "No computer
  paired", which is one more line under the list.
- The announcement was tried between two links of one computer, on its
  network: the one that waits is listed within five seconds, and stays
  listed about fifteen seconds after it stopped waiting, until the lookup of
  the local network lets it expire; choosing it then says that it does not
  answer. It was not tried between two computers: the tests keep the local
  network off.

## Alternatives considered

- **Disconnect that refuses nothing, and block apart.** Two states where one
  does: a disconnect that refuses nothing is undone by the other computer
  within seconds, as said under Context.
- **Offline as accepting off.** One state less. Closed still reaches the
  others and listens to the local network, which is what the laptop wants in
  a place it does not trust; offline is for when nothing at all should go out.
- **A switch for offline beside the one for accepting.** Two switches have
  four positions, and one of them, offline and open, means nothing.
- **The computers in the settings page.** One page less. They change while
  they are looked at, unlike settings, and the indicator, which says how they
  are, is where the eye goes to change them.
- **Pairing in a dialog over the window.** Seen at once wherever the user is;
  the page is where the result is seen, a line that appears, and the
  pairing waits there for the other computer for up to two minutes.

## References

- [ADR-0019](0019-the-daemon-is-replaced-on-request.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
  [ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md).
