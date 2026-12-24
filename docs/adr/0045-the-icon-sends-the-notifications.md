# ADR-0045: The icon sends the notifications, and a window says what is looked at

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0017](0017-agent-status-from-hooks-on-the-command-line.md),
  [ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md),
  [ADR-0040](0040-each-window-says-that-it-is-open.md) and
  [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md)

## Context

The desktop is told when an agent waits, when it is done, when it asks
something (ADR-0043) and when it proposes a session. The window sent those notifications. "Hide" closes the
window (ADR-0040), so there were none left when they matter most. The owner
asked whether the icon is the right place for them, or the daemon, or a
daemon for notifications alone.

Who sends them has to know three things: what the agents do, which session
the user is looking at, since nothing is said of that one, and which desktop
the user is in front of.

A notification also stayed once it was of no use: the agent had been
answered, and the desktop still said that it waited. With GPUI 0.3.0 on
Linux a window can do nothing about it: taking a notification back does
nothing there, and each one is new to the desktop.

What the server of notifications of COSMIC 1.12.0 does was read in its
sources, and seen on 2026-12-24 with that server on a session bus and a
screen of its own, in the compositor sway:

- it closes a notification for whoever gives its number, also for a program
  that is not the one that sent it, and also once its card has left the
  screen: it is then taken out of what the applet of the panel lists (this
  last part was read, and not seen);
- it says a click to the whole bus, after a token that lets a window take
  the focus.

So a program that starts again can take back, and be clicked on, what it
showed before. Other desktops were not looked at.

## Decision

**The icon sends every notification about a session**, whether a window is open or not. It
is the small program that is always there, on the computer the user is in
front of; it has the session bus, and the daemon tells it what changes.

**What is told does not change**: an agent that starts to wait, one that is
done, one that asks something, one that proposes a session; nothing for the
session that is looked at; and an agent with tasks in the background is not done (ADR-0039). The
rules are in `gypaete-client`, for the icon and for a window alike.

**A window says what is looked at**, on the socket of ADR-0040, which so far
only the icon wrote to. The icon says `tells` when it connects. The window
answers with what it has told by itself so far (`told`), then with the
session that is looked at (`looks`), and says `looks` again each time that
changes. The session looked at is the selected one, in a window that is
active, with nothing over it.

**A question goes by where it would be read.** ADR-0043 opens its panel in
front of the terminal it is asked from, when there is room, and tells the
user otherwise. The icon cannot know that, and has to before the question
comes. So the window also says, each time it changes, which sessions have
their questions shown there: those the panel lists, or would open for.

**A window tells by itself when no icon does**: with `--no-tray`, without
the program, or once the icon is gone. The connection is what says it: from
`tells` until it ends, the window tells nothing of a session.

**A notification is taken back once it is of no use**: the agent goes on,
the session ends or is closed, the proposal or the question is answered, or
the user looks at the session. There is one for the status of a session,
which the next status replaces, one for each proposal and one for each
question. That of a question stays when its session only ends, since the
question does. An icon that leaves for good takes back all of its own, since
nobody would hear a click on them.

**A click leads to the session** the way the menu does: in the window that
is open, else in the one on its way, else in a new one. There is never a
second window.

**An icon that starts again remembers.** Before it becomes another program,
it writes what it knew and what it shows to `tray.memory`. The next one
takes that file, asks the windows what they told in between, then the daemon
what there is, and tells what is new and was told by nobody. The file names
the process that wrote it, which stays the same across a restart, so that
one left by another process is not believed. The same comparison is made
when the daemon was replaced. An icon with no memory tells nothing of what
it finds when it starts.

**What is about no session stays with the window**: the notifications of the
worktrees that are merged at once (ADR-0044). They are about a repository,
and a click on them leads to a place that the socket of a window has no word
for. They can come to the icon later, in the same way.

## Consequences

- Hiding the window no longer silences Gypaete. Several windows no longer
  tell the same thing several times.
- While no window is open, nothing notifies of worktrees that are merged at
  once, and several windows each do. Nothing takes those back.
- A question whose session is closed is no longer notified, though it still
  waits. The eye of the icon and its menu still count it.
- The icon is not only for looking any more. With `--no-tray` and no icon
  there, things are as before this record: the window tells, and takes
  nothing back.
- `--no-tray` starts no icon. If there is one already, it tells.
- An icon that crashes loses its memory: its notifications stay, a click on
  them does nothing, and the next icon says nothing of what happened in
  between. Its eye, and the window, still show who waits.
- A click made in the moment an icon starts again is lost.
- A window that has just opened tells by itself until the icon has met it.
  A change in that moment can be told twice.
- What a window told by itself, it cannot take back, and nor can the icon.
- Of several sessions side by side, only the one that has the keys is looked
  at. The others are told, as before.
- A window of a build before this record does not say what is looked at. It
  tells by itself, and the icon says nothing while it is open. It is given a
  second to answer, once, when it is met.
- The version of the server of COSMIC that was read can stop answering in
  one case, which its authors fixed since. So the notifications are sent by
  a thread of their own, which waits five seconds for an answer at most: the
  menu and the eye do not wait for it.
- With two computers (milestone 4), the icon of the one the user is in front
  of will have to follow the daemons of both, and tell their sessions apart.
- How long a notification stays, and whether it is shown at all, is up to
  the desktop.

## Alternatives considered

- **The daemon.** It knows first, and is always there. But there is one for
  each machine (ADR-0002): that of the desktop computer would notify there
  while its owner is on the laptop, and one on a server has no desktop. It
  does not know what is looked at, and would have to be told by each window,
  for each user in front of it.
- **A daemon for notifications.** It would be connected to the daemon, have
  the session bus, be told by the windows, and stay when they close: that is
  the icon, a second time, with one more program to start, replace and stop.
- **The window while there is one, and the icon otherwise.** A window would
  not have to say what is looked at. But what is on the screen when the
  window closes belongs to nobody, each window tells, and nothing can be
  taken back while one is open.
- **Keep the window minimized, or its program without a window.** Turned
  down in ADR-0040, and it changes nothing for who closes the window.
