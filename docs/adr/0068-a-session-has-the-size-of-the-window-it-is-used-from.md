# ADR-0068: A session has the size of the window it is used from, and the others show it whole

- Status: Accepted
- Date: 2026-12-26
- Refines: [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** A terminal has one size, whoever looks at it. It becomes that of
the window the user acts in: opening the tab, clicking or typing there is
enough, each time they come back to a computer. The windows nobody uses show
the same terminal whole, reduced if they are smaller, and say so. What crosses
the link is compressed in a second step.

## Context

The owner works on the laptop, in another room, with the sessions of the
desktop computer. On 2026-12-26 they said that back at the desktop computer
the terminal has the size of the laptop, which they do not want, that a total
synchronization is not the right way in, that it should rather be the messages
that are sent, and that this one seems wasteful.

**The size today**, read in the code and tried that day in the window, drawn
off screen, with a second client that stands for the laptop:

- A window asks for the size it has room for when it opens a session and when
  its own room changes. The daemon passes it to the host as it is: the last
  one that asks wins.
- A window does not ask again for a size it asked for already. A session that
  was opened on the desktop computer, then on the laptop, keeps the size of the
  laptop. **Typing in the window of the desktop computer does not take it back,
  nor does leaving the tab and coming back.** Only giving the window another
  size does. This is what the owner sees.
- A window with more room shows the terminal in its corner. One with less
  room cuts it, on the right and at the bottom: the line one types on is
  out of sight.

**What a terminal allows.** The program draws for one width. Claude Code draws
its whole screen again for another one, in full screen as the owner has it.
Two windows can have two sizes one after the other, never at once, unless what
they show is no longer the terminal (see Alternatives).

**What crosses the link**, measured that day with two links and two daemons on
one computer, in a network of their own, a grid of 200 by 50 and a client that
draws 60 times a second at most. The agent is a real Claude Code 2.1.358,
recorded once and replayed.

| | The program printed | On the network, both ways | The same, compressed (estimate) |
|---|---|---|---|
| A shell where nothing happens, 40 s | 0 | 6 kB | |
| An agent that answers, its tab not shown, 18 s | 85 kB | 8 kB | |
| The same, shown: an answer of 3.5 kB of text | 85 kB | 644 kB, 35 kB/s | 62 kB |
| A prompt of 114 characters typed in Claude Code, 16 s | 42 kB | 1.1 MB, 69 kB/s | 34 kB |
| What Claude Code animates when it starts, 21 s | 241 kB | 7.0 MB, 331 kB/s | 214 kB |
| Lines of 200 characters without end | not counted | 7.3 MB/s | about 1 MB/s |

So the owner is right about the waste, and it is not what makes anything slow
on a home network: what is not shown costs nothing, and an answer that is
written takes about 0.3 Mbit/s. But it is 180 times the text of the answer,
and 7 times what the program printed. A changed row is sent whole, twelve
bytes for each of its cells. Compression was estimated on the bytes of the
messages, with zlib at its fastest, one stream flushed after each message.

## Decision

**The session has the size of the window it is used from.** A window that
shows a session of another size than its room takes it, by asking for its own
size, when the user acts there:

- opens the tab, or comes back to it;
- comes back to the window from another one of the desktop;
- clicks in the terminal, types or pastes.

Not when the program prints, when the pointer only moves, nor when a window
is connected again by itself after a cut: a laptop left open in another room
takes nothing back. A window whose session another one took does not ask for
a size when its room changes, until it is used again. A tab that comes on the
screen by itself, since the one before it is gone, is taken only if a key or a
button was pressed in that window in the last 20 seconds: the user closed the
one before, rather than someone at the other computer.

The click that takes the session only does that: the program is not told of
it, since what was under the pointer is about to move. A key goes to the
program, after the new size. `gypaete attach` takes a session when one types
in it, as a window does.

**The other windows show the terminal whole.** With more room, it stays as it
is, and what is around it is grayed. With less, it is drawn smaller, until
all of it fits. A line says: "Has the size of another window. Click or type to
use it here."

**In three steps**, each one used before the next:

1. The two rules above, in the client library and the window. The protocol,
   the daemon and the hosts do not change, so it works at once with the
   sessions that run, as soon as each window is of the new build. Built on
   2026-12-26.
2. What crosses the link is compressed by `gypaete-link`, one stream per
   client, flushed after each message, under a second name of its protocol
   offered beside the first. The client protocol does not change, and nothing
   is compressed on one computer. Built on 2026-12-26.
3. The line says where: "Used on laptop". The daemon has to tell which client
   gave the size, which needs a field in the protocol.

## Consequences

- One user, in one place at a time, has the terminal at the size of the
  screen in front of them, without thinking of it.
- Looking at a session from the laptop resizes it: its program draws again,
  which sends a whole screen, 15 to 118 kB as measured. A selection of text
  is lost, as at any resize
  ([ADR-0034](0034-a-selection-reaches-into-the-history-by-line-numbers.md)).
- What a program that is not in full screen printed for one width is cut
  again for the other, as in any terminal.
- Two people who type in one session would take it from each other at each
  key. Gypaete is for one user.
- The phone follows the same rule: while one types there, the terminal is as
  narrow as the phone, and a click on the computer takes it back.
- Compressing costs processor time on both computers: at worst 0.18 ms for a
  message, and nothing that shows in the time a key takes
  ([measured](../performance.md#what-crosses-the-link) with step 2). The
  answer of the table took 109 kB of the network, and the prompt 72 kB.
- The length of what is compressed says a little of what is in it, to someone
  who listens on the network and can also have a text of theirs shown in the
  same terminal. Nothing else of it is readable, as before. Accepted, for
  computers of one user.
- Both links have to be of the new build for anything to be compressed: the
  one that runs is replaced from the page "Computers".

## Alternatives considered

- **Typing and clicking take the session, opening it only looks.** Nothing
  moves when one glances at an agent. But one would find each session
  at the wrong size, and read it reduced on the laptop, before the first
  click. tmux takes on attaching as well.
- **A button to take the session**, or a size that is fixed. Nothing moves by
  surprise. One more thing to do at each change of room, which is the
  annoyance itself.
- **The smallest window wins**, as in zellij and in tmux before 3.1. Nothing is
  ever cut. The desktop computer stays at the size of a laptop left open in
  another room. zellij has requests against it
  ([#3710](https://github.com/zellij-org/zellij/issues/3710),
  [#4253](https://github.com/zellij-org/zellij/issues/4253)).
- **The largest wins.** The laptop never sees the whole terminal at its size.
- **The messages rather than the terminal**: the window draws the conversation
  itself, each at its width, and only the text crosses. It is what the owner
  describes, and the only way to have two layouts at once. The transcript of
  Claude Code can be read as it is written, but its format is "internal to
  Claude Code and changes between versions"; what is not in it, such as a
  question or a menu that is open, would have to be drawn and answered in
  another way, for each agent. This is the structured mode that
  [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md) puts
  after v1, and it stays there. The phone is what will want it first.
- **Remote Control of Claude Code**, which exists today: `/remote-control` in
  a session of the desktop computer, then claude.ai/code on the laptop. The
  conversation is synchronized and each device has its own page. It goes
  through Anthropic, where the transcript is stored, and it is outside of
  Gypaete and for Claude Code only. The owner can use it without anything
  being built.
- **Fewer bytes for each cell** in the protocol. It would help on one computer
  too, and needs a new encoding that every client reads. Compression gives
  more for less, where bytes count.
- **The output of the program instead of the screen**, as SSH does. Seven
  times lighter than today on an answer, and heavier than the screen
  compressed. ADR-0015 rejected it for what a client that attaches would miss.

## References

- `RemoteTerminal::resize` in `crates/gypaete-client/src/terminal.rs`,
  `ClientRequest::Resize` in `crates/gypaete-daemon/src/registry/requests.rs`,
  `TerminalElement::prepaint` in
  `crates/gypaete-desktop/src/terminal_element.rs`.
- tmux: `window-size`, whose value `latest` "uses the size of the client that
  had the most recent activity", the default since 3.1
  ([manual](https://raw.githubusercontent.com/tmux/tmux/master/tmux.1),
  [changes](https://raw.githubusercontent.com/tmux/tmux/master/CHANGES)). In
  its source, a key, a client that attaches and one that is resized count as
  activity.
- zellij since 0.45: each tab has the size of the smallest client that looks
  at it ([options](https://raw.githubusercontent.com/zellij-org/zellij-org.github.io/main/docs/src/options.md)); clients that
  only watch are cropped or padded
  ([#4487](https://github.com/zellij-org/zellij/pull/4487)).
- mosh sends the state of the screen, as ADR-0015 does, and at most 50 frames
  a second ([paper](https://mosh.org/mosh-paper.pdf)).
- Claude Code:
  [Remote Control](https://code.claude.com/docs/en/remote-control),
  [the format of transcripts](https://code.claude.com/docs/en/sessions).
- The measurements, and how they were made:
  [performance.md](../performance.md#what-crosses-the-link).
