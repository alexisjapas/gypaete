# ADR-0069: One relay at a time, and what a refused stranger can see

- Status: Accepted
- Date: 2026-12-31
- Refines: [ADR-0068](0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md)

**In short.** A trial of the public relays showed that two things ADR-0068
took for granted are not so. iroh does not follow the order of a list of
relays, so Gypaete follows it itself: one relay at a time, the next one when it
fails. And a stranger who has the public key of a computer and insists sees its
addresses, though it is refused each time. This is accepted for now, and said in
the guide.

## Context

The trial was made on 2026-12-31 with iroh 1.7.0, throwaway keys and simulated
networks, behind one real router. Reaching a computer again after both changed
networks works. Two things did not go as written:

- iroh keeps its relays as a set and chooses by the delay it measures. From the
  house of the owner it chose the one in the United States in nearly every run,
  though the European one is nearer. A key and its answer took 191 ms (median)
  that way, and 56 ms with the European relay alone. Idle, four relays cost
  about 206 MB a day and one about 75 MB.
- iroh begins to send the addresses of a computer before the link can refuse
  the caller. In 6 of 61 attempts a stranger was sent some, and was then
  refused. Nothing stops a stranger from trying again: whoever insists sees
  them, those on the local network included.

## Decision

**Gypaete gives iroh one relay at a time**, the first of the list that works,
and goes to the next when it fails. It comes back to the first one when that
one works again. The public relays are in the list with the European one first.

**That a stranger who insists sees the addresses is accepted for now.** It
takes the public key of the computer, which its paired devices have, those that
were forgotten too, which the relay sees, and which the link announces on the
local network while it lets others in. It gives no access. Through a relay, the
link hears ten tries of keys that are not paired, then one a minute: this
lessens what they cost, and only delays who insists. The guide
says it in plain words, where it says what a relay sees. A way to refuse
earlier is looked for before Gypaete is given to people other than its owner.

## Consequences

- The order of the list means something, and a relay of the owner's, put first,
  is really the one that is used.
- Changing relay is code of ours: what notices that one failed, without a
  periodic timer of ours, and how the paired computers learn where to go. The
  two ends can be on different relays for a while.
- A relay that fails cuts the connections it carries until the next one is
  used.
- The European relay suits the owner. Somebody far from it changes the order.

## Alternatives considered

- **Leave the choice to iroh.** Nothing to write. The order would mean nothing,
  and the choice was the slow one here.
- **All the relays, without the discovery of addresses that misled iroh.** It
  then chose the European one, but no longer learns its own public address, and
  direct connections away from home become unlikely.
- **A secret shared at the pairing, checked before anything is sent.** It would
  close the second point. It is only an idea today, and it changes the protocol
  of the link.
