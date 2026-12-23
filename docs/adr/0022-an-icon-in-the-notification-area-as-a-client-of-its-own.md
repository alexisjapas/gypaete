# ADR-0022: An icon in the notification area, as a client of its own

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0019](0019-the-daemon-is-replaced-on-request.md)

## Context

The daemon and its sessions outlive every window
([ADR-0002](0002-daemon-per-machine-with-thin-clients.md)). Once the last
window is closed, nothing on the desktop shows that Gypaete runs or that an
agent waits, and nothing stops it short of a terminal. On 2026-12-23 the
owner asked for an icon in the notification area, as Steam or Signal have
one, to see that and to restart or stop Gypaete from it, with only the
entries that are used.

After an upgrade, three kinds of process are still the build before: the
daemon, the windows and the session hosts.
[ADR-0019](0019-the-daemon-is-replaced-on-request.md) replaces the daemon on
request. A window whose build was replaced only said so: closing it and
opening Gypaete again was left to the user.

What an icon is, on the desktops this runs on:

- A notification area on Linux shows items that follow the
  [StatusNotifierItem](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/)
  protocol on the session bus (D-Bus). An item gives its icon by name, with
  a directory to find it in, or as pixels; its menu is a second object on
  the bus.
- Areas do not read the same parts of it. The status applet of COSMIC, read
  in its sources on 2026-12-23
  ([cosmic-applets](https://github.com/pop-os/cosmic-applets), commit
  `a01d2a8`), takes the name of the icon, its directory, its pixels and its
  menu. The name comes first and the pixels are used without one. It reads
  neither the status of the item, nor its icon for attention, nor its title,
  nor its tooltip. In its release 1.12.0, which the owner runs, a right
  click opens the menu of the item, and a left click asks the item to act,
  unless the item says that it is a menu and nothing else: its menu opens
  then.
- [`ksni`](https://crates.io/crates/ksni) 0.3.9 implements the protocol and
  its menus in Rust, on `zbus` 5, which the dependencies of GPUI already
  bring. It has no `unsafe` code. Its licence is the Unlicense, which
  `deny.toml` does not allow in general.

## Decision

**The icon is a program of its own, `gypaete-tray`, and a client of the
daemon.** It subscribes to the sessions as a window does and holds no state.
There is one per runtime directory: it holds a lock, `tray.lock`, and a
second one ends at once. The window starts it when it opens, unless it is
given `--no-tray`. The icon starts no daemon. When none runs it shows that
Gypaete is stopped, and the kernel tells it when the socket of a daemon
appears in the directory. It leaves when the session bus is gone.

**It speaks to the notification area through `ksni`, behind one module**,
like the other dependencies that are hard to replace. `deny.toml` allows the
Unlicense for that crate alone.

**Each state is a drawing with a name of its own.** The eye of a bearded
vulture is open while the daemon runs, and is closed when no daemon runs.
Its red globe has four sizes, for no agent that works, one or two, more, and
the largest while an agent waits for the user. They
are SVG files kept in the program. At start it writes them in `icons/` of the
runtime directory and names that directory to the area, which draws them at
the size and the scale of its panel. The same drawings are also given as
pixels, at six sizes, for an area that takes those. The status of the item
says that an agent waits as well, for the areas that read it.

**Its menu holds what is used.** A line for each session whose agent waits,
which opens the window on that session. "Open Gypaete". "Restart Gypaete".
"Stop everything", whose one line is behind it: opening it is the
confirmation. There is no line to stop the daemon alone: the sessions would
go on with nothing to show them, and the command line does it.

**A click on the icon opens that menu, whichever button it is.** The item
says that it is a menu and nothing else, and has no action of its own. As
first built, a left click opened the window. The owner saw that in their
panel the same day: each click opened one more window, which they did not
want.

**"Restart Gypaete" goes on in the build that is installed.** The icon runs
the program it was started as again, in its own place. That program first
replaces the daemon by the one of its build
([ADR-0019](0019-the-daemon-is-replaced-on-request.md)), then shows the
icon. The window starts the icon by the path the window itself was started
with, so that a link an installation moves to each new build leads the icon
to the next one too. A window that learns that its build was replaced opens
what is now where it was started from, on the session it shows, and closes,
when that is another build. Otherwise it says that it was replaced, as
before.

**An icon becomes the build of the window opened last.** The second icon,
before it ends, leaves the path of its program in `tray.next`. The icon that
is there is told by the kernel, and runs that program in its own place when
it is another build than itself.

**Everything is ended by one request, `Quit`.** The daemon tells the clients
that subscribed, with a `Quitting` event, then closes every session, starts
no other, answers once they have ended, and stops. The sessions are stopped,
not forgotten: they are listed the next time and can be started again
([ADR-0023](0023-sessions-are-kept-and-started-again-on-request.md)). A window that is told
closes, and starts no daemon when it is hung up on. The icon leaves when the
daemon hangs up.

## Consequences

- After an upgrade, one line of the menu replaces the daemon, the icon and
  the windows,
  when Gypaete was started through a path that leads to the new build: a
  program built again in place, or a link moved to each build, which is what
  `scripts/gypaete-dev` keeps. Started from a path of the Nix store, which
  never changes, the icon restarts the build it is; the window of the new
  build, once opened, brings the icon to that build.
- A window that opens again shows the same session. What it scrolled back to
  and what was selected in it are lost.
- The hosts are not replaced, as before: a session keeps the host it was
  started with until it ends.
- One more program to install, of 8.1 MB in the Nix package, and one more
  process: 8.4 MB resident with one session listed, read once on 2026-12-23
  from `/proc`, on a bus without a notification area. Three more crates in
  the lockfile: `ksni`, `arc-swap` and `task-local`.
- The `gypaete` program, which every hook of an agent starts, links neither
  the library that speaks to the bus nor the one that draws.
- Nothing starts the icon with the desktop session: it appears with the
  first window. On a desktop without a notification area it shows nothing,
  and waits for one.
- "Open Gypaete" opens one more window each time. Nothing brings a window
  that is open to the front.
- A window built before this record does not know `Quitting`: hung up on, it
  starts a daemon again. A daemon built before it does not know `Quit`: the
  icon says so in its menu, and restarting comes first.
- The line that ends the icon, or runs it again, is not answered on the bus:
  the area that sent the click is told that the item went away.
- `ksni` does not tell when the session bus is lost, and its thread panics
  then. The icon keeps a second connection to the bus, only to be told that
  it ended, and leaves. What the panic says can be in `tray.log`.
- Two installations that share a runtime directory take the icon from each
  other, each time a window of one is opened.
- The icon is specific to Linux, like the watch it keeps on the runtime
  directory.
- It was tried in tests that run the real program on a session bus of their
  own, in front of a stand-in for the notification area, and by hand the
  same way with the real `gypaete`. The owner saw it as first built in the
  panel of COSMIC 1.12.0, on 2026-12-23: the eye had room around it and
  looked smaller than the icons next to it, and a click opened a window. The
  eye was drawn larger and a click opens the menu since then. Neither change
  was seen in a panel yet: what COSMIC does with them is known from its
  sources only.
- When clients connect from other machines (milestone 4), who may ask for
  `Quit` has to be decided with who may stop the daemon. If the daemon runs
  as a service one day (an
  [idea for later](../ideas.md#the-daemon-as-a-service), not a plan), both
  have to agree with the service manager.

## Alternatives considered

- **The daemon shows the icon.** No program and no process more. But the
  daemon also runs where there is no desktop, the program that runs hosts
  and hooks would link the bus and the drawing, and an icon that replaces
  the daemon would replace itself.
- **The window stays in the background and shows the icon**, as Steam and
  Signal do. No new program. But a GPUI application then stays in memory to
  show an icon, and after an upgrade it is the build before, which is what
  has to be replaced.
- **A `gypaete tray` command of the same program.** One file to install.
  The bus and the drawing would be linked into the program started for
  every hook.
- **Speak the protocol with `zbus` alone.** No exception for a licence. The
  item and its menus are several hundred lines of protocol to write, test
  and keep; `ksni` is behind one module and can still be replaced by them.
- **The library of GTK for application indicators.** A C library and the
  main loop of a toolkit the project does not use.
- **A click that opens the window**, as Steam and Signal bring theirs to the
  front. Nothing brings a window of Gypaete to the front yet, so each click
  opened one more. It was built first, and the owner did not want it.
- **One icon, and its status to say that an agent waits**, as the protocol
  means it. COSMIC does not read the status. It is set as well.
- **Pixels only.** Nothing to write on disk. An area that scales pixels
  blurs them, and an SVG it finds by name is drawn at its own scale.
- **Install the drawings in the icon theme of the user.** They would be
  found without a directory to name. It writes in the home of the user, and
  two builds would share one set of drawings.
- **Close each session and then stop the daemon, from the icon.** No new
  request. A session started meanwhile would be left without a daemon, and
  the windows, hung up on, would start one again.
- **A dialog to confirm.** Clearer than a line behind another. It needs a
  toolkit in the icon, or the window to be opened to ask.
- **A second icon that takes the place of the first**, which it ends. That
  needs the process identifier of the first in a file, and a signal. Running
  the other program in place needs neither, and the icon does not leave the
  bus for longer than that takes.

## References

- [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0004](0004-gpui-for-the-desktop-ui.md),
  [ADR-0019](0019-the-daemon-is-replaced-on-request.md)
- [StatusNotifierItem](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/)
