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
- [x] A build that Nix reproduces (ADR-0008)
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

## To try

### Put it on the phone

- Open: on the phone, Settings, "About phone": touch "Build number" seven times, then turn on "USB debugging" in "Developer options". Plug the phone into the computer.
- Do: in the folder of the project on the computer, type `nix run path:.#install-phone`, and say yes on the phone when it asks whether this computer is allowed. Then, in the window, open the page "Computers" and choose "Pair a phone"; on the phone, choose "Pair a computer" and point it at the code.
- Expect: the first time takes long, for it downloads the tools of Android, several GB. Then the application opens by itself, both show the same six digits, and once you said so on the computer your projects are on the phone.

### Talk with an agent

- Open: on the phone, an agent of Claude Code that you started as a conversation, as they are by default.
- Do: read what it did, write to it, then ask it for something it needs a permission for, and answer on the phone. Do it once with a command, and once with a long file to write.
- Expect: you read it as easily as in the window, the command is shown whole before "Allow once", and the long file has to be opened with "Read all of it" before you can allow it.

### Away from home

- Open: at home, on the page "Computers", say yes to reaching this computer from anywhere, and leave it on. Then go out, with the Wi-Fi of the phone turned off.
- Do: open the application, answer an agent that waits, then put the phone away for ten minutes and open it again.
- Expect: what waits is there within a few seconds, the answer reaches the agent, and the second time it connects again without being asked.

### Merge the work of an agent from the phone

- Open: under what waits, some work that is ready and was reviewed.
- Do: read its card, then "Merge".
- Expect: the work is in the main branch of the computer, and nothing was pushed. When it cannot be merged from the phone, it says why.

## Where it stands

The application exists. It was tried on an emulator with Android 16, never on a
real phone, and with stand-ins for the agents. It is paired by a code it reads
(ADR-0070). In it, one reads the conversation of an agent, answers what it asks
and writes to it. Something is allowed once, and only after all of it was in
sight. An agent in its terminal is answered there. The work of an agent can be
merged once it was reviewed with nothing left open, which pushes nothing.

It does not tell of anything while it is not on the screen: notifications need
the push service of Google, and come after this milestone.
