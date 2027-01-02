# A client for the phone

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Away from the desk
- Needs: all-projects, other-computers

Follow the work and drive it when away from the computer, with a native client
that is fast and fluid. The computer stays the main cockpit.

## Steps

- [x] A client that shares its core with the others (ADR-0008)
- [x] Pairing by QR code
- [x] The status of the agents, and their terminals
- [x] Answer an agent that waits
- [x] An agent without its terminal is read, answered and told
- [ ] A build that Nix reproduces (ADR-0008)
- [ ] Used on a real phone, away from home

## What is decided

By the owner, on 2026-12-31:

- It opens on what waits for them.
- A command can be allowed from the phone: once, and shown whole.
- From the phone, one can merge the work of an agent. Advised: only work that was
  reviewed and has no conflict, and the phone does not push it.
- Android first. An iPhone stays possible, each platform with a client of its
  own over the same core (ADR-0008).
- It works away from home, simply.

## Where it stands

The application exists. It was tried on an emulator with Android 16, never on a
real phone, and with stand-ins for the agents. It is paired by a code it reads
(ADR-0070). In it, one reads the conversation of an agent, answers what it asks
and writes to it. Something is allowed once, and only after all of it was in
sight. An agent in its terminal is answered there. The work of an agent can be
merged once it was reviewed with nothing left open, which pushes nothing.

It does not tell of anything while it is not on the screen: notifications need
the push service of Google, and come after this milestone.
