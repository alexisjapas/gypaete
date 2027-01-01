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
- [ ] A build that Nix reproduces (ADR-0008)
- [ ] Used on a real phone, away from home

## What is decided

By the owner, on 2026-12-31:

- It opens on what waits for them.
- A command can be allowed from the phone: once, and shown whole.
- A merge can be asked from the phone. Advised: a branch that was reviewed, has
  no conflict, and is not pushed by it.
- Android first. An iPhone stays possible, each platform with a client of its
  own over the same core (ADR-0008).
- It works away from home, simply.

## Where it stands

The application is there, tried on an emulator with Android 16. It is paired by a
code it reads (ADR-0070, proposed). Permissions are answered in the terminal of
the agent, where the command is shown whole. A merge is offered for what was
reviewed with nothing left open, and pushes nothing.

Notifications while the application is not on the screen are not there: they
need the push service of Google, and come after this milestone.
