# ADR-0069: One relay at a time, and what a refused stranger can see

- Status: Accepted
- Date: 2026-12-31
- Refines: [ADR-0068](0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md)

**In short.** A trial of the public relays showed that two things ADR-0068
took for granted are not so. iroh does not follow the order of a list of
relays, so Gypaete follows it itself: one relay at a time, the next one when it
fails. And a stranger who has the public key of a computer was sent its
addresses, though it was refused each time. Through a relay it now gets no
answer at all. By a direct address it is still refused only after some were
sent: this is accepted for now, and said in the guide.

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
  the caller. In 6 of 61 attempts the program of a stranger showed some, those
  on the local network included. They are sent more often than that: counted
  later as they arrive, on one computer with a relay of its own, they were in
  10 of 10 attempts through the relay.

A relay names the key of who comes before the handshake. Who comes by a direct
address says its key only in the handshake.

## Decision

**Gypaete gives iroh one relay at a time**, the first of the list that works,
and goes to the next when it fails. It comes back to the first one when that
one works again. The public relays are in the list with the European one first.

**Through a relay, a key that is not paired gets no answer.** Its attempt is
dropped before the handshake, without a word that would tell it more. In 200
attempts through a relay of the tests, a stranger was sent nothing. This holds
as long as the relay tells the truth about the key: one that lies takes a
stranger as far as a direct address does, where it is refused.

**What a stranger sees by a direct address is accepted for now.** It takes the
public key of the computer, which its paired devices have, those that were
forgotten too, which the relay sees, and which the link announces on the local
network, with the addresses, while it lets others in. It takes one of its
addresses as well. It gives no access. The guide says it in plain words, where
it says what a relay sees.

## Consequences

- The order of the list means something, and a relay of the owner's, put first,
  is really the one that is used.
- Changing relay is code of ours: what notices that one failed, without a
  periodic timer of ours, and how the paired computers learn where to go. The
  two ends can be on different relays for a while. While the first is not the
  one that is used, it is tried again after waits that double up to about an
  hour, and go on: nothing else would say that it works again.
- A relay that fails cuts the connections it carries until the next one is
  used.
- A computer that was forgotten while it was away is not told so through a
  relay, as ADR-0051 has it: this computer does not answer it.
- Who has the public key can still learn whether the computer is at a relay,
  and when it leaves: iroh answers a packet of a version of QUIC it does not
  know with those it knows, before the link hears of it. There is no address
  in that answer.
- By a direct address, 55 of 60 attempts one after the other were sent the
  other addresses of the computer before the refusal, and 133 of 200 made ten
  at a time.
- The European relay suits the owner. Somebody far from it changes the order.

## Alternatives considered

- **Leave the choice to iroh.** Nothing to write. The order would mean nothing,
  and the choice was the slow one here.
- **All the relays, without the discovery of addresses that misled iroh.** It
  then chose the European one, but no longer learns its own public address, and
  direct connections away from home become unlikely.
- **A secret shared at the pairing, checked before anything is sent.** It would
  close what is left by a direct address. It is only an idea today, and it
  changes the protocol of the link.
- **Hear a few attempts through a relay, then one a minute.** A computer that
  was forgotten was told so. It only delayed who insisted.
