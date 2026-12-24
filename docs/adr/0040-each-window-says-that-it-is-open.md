# ADR-0040: Each window says that it is open, and the icon hides it

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)

## Context

The menu of the icon always said "Open Gypaete", and opened one more window
each time, also when one was open. The owner asked that it says "Hide" while
a window is open, and "Open" while it is hidden.

The icon has to know whether a window is open, without looking again and
again, also when the window crashed. It did not: a window it starts is a
program of its own, and most windows are not started by it.

What hiding can be, on Linux, with GPUI 0.3.0 and COSMIC 1.12.0, read in
their sources on 2026-12-24:

- GPUI has no way to hide a window and keep it: `App::hide` does nothing.
- A window can ask to be minimized. Nothing tells it that it was, by itself
  or by its user, nor that it is no longer.
- A window that asks for the focus is given it by the compositor of COSMIC,
  minimized or not, unless it runs in a sandbox or its user chose otherwise.
  Other compositors want to know of a recent click in that window.

## Decision

**Each window listens on a socket of its own**, `windows/<process>-<n>.sock`
in the runtime directory, for as long as it is open. The icon is told by the
kernel when one appears, and connects to it. Being connected is what says
that the window is open: the kernel ends the connection when the window
does, however it ends. Nothing is asked again after a delay.

**What a window is asked is a line of text**: `hide`, or `show` with the
session to show, if any. A window leaves a line it does not know. It answers
nothing.

**Hiding closes the window**, as its own button does. The sessions go on, and
the next window opens as the last one was left: its size, its place, its
tabs. "Hide Gypaete" closes every window that is open.

**The icon opens no second window.** While one is open, the line of a session
that waits leads that window to the session, and asks for the focus. With
several, it is the one opened last. While one is on its way, no other is
started.

## Consequences

- The menu says what is there, also after a crash, and for a window started
  from a terminal or by the desktop.
- What closing the window loses, hiding it loses: a prompt that was open,
  what was selected, how far a terminal was scrolled back. "Open" starts a
  program, which takes longer than showing a window that was kept.
- The notifications come from the window: while it is hidden there are none.
  The eye of the icon still opens wide when an agent waits, and the menu
  still has a line for it.
- A window that is minimized is open: the menu says "Hide".
- With several windows, "Hide" closes them all and "Open" brings back one.
- A window can still be opened next to another, with its command.
- A window of a build before this record has no socket: the icon does not
  know of it.
- The icon has one more thread for the directory, and one for each window.
- Whether the window comes to the front from the line of a session was read
  in the sources of COSMIC, and not seen there.

## Alternatives considered

- **Minimize the window.** Nothing is lost, the notifications go on, and it
  comes back at once. But the desktop tells nobody that a window is
  minimized: once its user does it, the menu is wrong. And on a compositor
  that is stricter than that of COSMIC, nothing brings the window back.
- **Close the window and keep its program.** It would open faster, and could
  still notify. A GPUI application then stays in memory with nothing to show,
  as ADR-0022 did not want, and what the window does has to be taken apart
  from the window.
- **The daemon says how many windows are connected.** It knows its clients,
  and no socket is added. But the windows of another machine are to connect
  to it too (milestone 4), the icon has to know when no daemon runs, and the
  daemon would carry requests between two of its clients.
- **A name on the session bus**, as desktop applications do. The window would
  be tied to a bus that the icon alone needs so far.
