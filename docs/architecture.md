# Architecture

This document describes how Gypaete is put together and why. Each structuring
choice has an [architecture decision record](adr/README.md) with the
alternatives that were rejected; this document links to them rather than
repeating them.

**Read this first:** Gypaete is in milestone 3. What exists today is the
skeleton of the target architecture on one Linux machine: a daemon, one host
process per session, a protocol over a local socket, a command-line client,
a desktop client and an icon in the notification area; the status of Claude
Code sessions; repositories and worktrees, with a task started from either
client; the changes of a worktree, read before it is merged. There is no
database and no remote access yet. Everything below describes
the target architecture unless it is explicitly marked **exists today**.
Names of commands and environment variables that do not exist yet are
provisional.

Milestone 1 rests on three decisions accepted on 2026-12-23:
[ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md),
[ADR-0015](adr/0015-clients-pull-grid-updates.md) and
[ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md), which
supersedes [ADR-0006](adr/0006-session-host-process.md). ADR-0015 was accepted
on one condition: the scroll position that the clients of a session shared
must be able to become each client's own. It has since 2026-12-23, by
[ADR-0021](adr/0021-each-client-has-its-own-place-in-the-history.md).

What milestone 2 added rests on three more, which the owner accepted on
2026-12-23 with the others up to ADR-0028:
[ADR-0017](adr/0017-agent-status-from-hooks-given-at-launch.md),
[ADR-0018](adr/0018-git-is-the-record-of-worktrees.md) and
[ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md). So does the
selection of text, which milestone 1 had left out:
[ADR-0020](adr/0020-text-is-selected-by-each-client.md). So does the icon of
the notification area, which the owner asked for on 2026-12-23:
[ADR-0022](adr/0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md).

## Overview

One daemon per machine owns everything that must outlive a window: agent
sessions, worktrees, git state, and the database. The desktop
application, the Android application and the CLI are clients of that daemon and
speak the same versioned protocol, over a local socket on the same machine or
over iroh from anywhere else.
([ADR-0002](adr/0002-daemon-per-machine-with-thin-clients.md))

```mermaid
flowchart LR
  subgraph machine["One machine (workstation or VPS)"]
    daemon["gypaete daemon"]
    db[("SQLite<br/>planned")]
    h1["gypaete host<br/>session 1"]
    h2["gypaete host<br/>session 2"]
    a1["claude<br/>in a PTY"]
    a2["codex<br/>in a PTY"]
    daemon --- db
    daemon <-->|host socket| h1
    daemon <-->|host socket| h2
    h1 --- a1
    h2 --- a2
    a1 -.->|hooks| daemon
    a2 -.->|hooks| daemon
  end
  desktop["Desktop client<br/>GPUI"] <-->|local socket| daemon
  cli["CLI"] <-->|local socket| daemon
  tray["Icon of the<br/>notification area"] <-->|local socket| daemon
  phone["Android client"] <-->|"iroh: QUIC, end-to-end encrypted"| daemon
```

The mobile requirement is what forces this shape. A phone cannot reach state
that lives inside a desktop window, and a VPS has no window at all. Once the
state lives in a daemon for the phone's sake, making the desktop a client of
the same daemon costs little and buys stability: the UI can crash or be closed
without consequence.

## Processes

There are five programs. `gypaete` is the command-line client, and also runs
the daemon (`gypaete daemon`) and the session hosts (`gypaete host`, which only
the daemon starts). `gypaete-desktop` is the desktop application.
`gypaete-tray` is the icon of the notification area, which the desktop
application starts. One program for the daemon, the hosts and the CLI means
one file to install, and a daemon that can always start hosts of its own
version. The icon is apart so that this program, which every hook of an
agent starts, links nothing of a desktop. `gypaete-link` carries the
connections of the other computers of the user, and is the only program with
iroh, tokio and a socket on the network
([ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md)).
`gypaete-voice` writes what is said, and is the only one with an engine that
recognizes speech and the only one that opens a microphone
([ADR-0069](adr/0069-gypaete-writes-what-is-said-to-the-window.md)).

### Daemon (`gypaete daemon`)

One per machine and per user. In the target architecture it owns the session
registry, the worktrees it created, the endpoint that agent hooks report to,
and the SQLite database. It has no UI.

**Exists today:** the session registry, and the repositories. The daemon
starts a host for each new session, relays requests and events between
clients and hosts, and tells clients which sessions exist. It keeps three
things on disk: the number of the next session, the list of the
repositories it was told about, and what it takes to start each session
again (see [Sessions and survival](#sessions-and-survival)). When it starts,
it finds the sessions that are running by connecting to the host sockets in
its runtime directory, and those that are stopped in what it kept. It
creates and removes worktrees by running git (see [Worktrees](#worktrees)).

A client that finds no daemon starts one, which then outlives it. Running it
as a service of the system was planned, and is now among the
[ideas for later](ideas.md#the-daemon-as-a-service): the owner put it aside
on 2026-12-23.

**Exists today:** the daemon is replaced on request, and never by itself
([ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md)). A daemon
outlives the program it was started from: after an upgrade, or a build, the
clients are new and the daemon is not.

- The daemon tells each client which build of its program it is: where the
  file is, its length and its date, as they were when it started. A client
  on the same machine compares that with the `gypaete` it would start a
  daemon with, and says when they differ: the window where its buttons are,
  `gypaete list` in a note.
- A client asks the daemon to stop: `gypaete daemon stop`. The daemon stops
  taking clients in, removes its socket, hangs up on the clients it has and
  lets go of the hosts. The sessions go on, and the next daemon finds their
  hosts. A daemon that is told to terminate, as when the machine shuts
  down, stops the same way.
- A daemon is replaced by the one that takes its place: `gypaete daemon
  --replace`, which is what `gypaete daemon restart` and "Restart the
  daemon" in the window run. It takes the lock that serializes the start of
  daemons, asks the daemon that runs to stop, waits for it to be gone, and
  starts. A client that is hung up on starts the daemon of its own program
  when it finds none: that one waits on the lock and finds the place taken,
  so the client ends up on the daemon that was asked for, whatever build
  the client is.
- A daemon tells each client which builds it took the place of: the one it
  replaced, and those that one had replaced, at most 16. A client whose
  program is one of them says that it is the one out of date, not the
  daemon. The window then asks to be closed and opened again, and does not
  offer to restart the daemon, which would bring back what was replaced.
- A host tells the daemon which build it is, and the daemon says of each
  session whether its host is another build than itself: a host stays the
  build that started it until its session ends. The window says so in the
  line of the session, `gypaete list` in a note.

A desktop client connecting to several daemons at once, for example the one on
the workstation and the one on a VPS, is planned.

### Session host (`gypaete host`)

**Exists today.** One process per session. It creates the pseudo-terminal,
starts the program in it, and keeps the state of its terminal: the screen, the
scrollback, the input modes. It answers one daemon at a time.
([ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md), which
superseded [ADR-0006](adr/0006-session-host-process.md))

It exists because of a property of pseudo-terminals: when the process holding
the controlling end goes away, the program running inside receives a hang-up
and normally dies. If the daemon held the pseudo-terminals itself, every daemon
crash or upgrade would kill every agent.

ADR-0006 planned a host that only forwards bytes and remembers a bounded
amount of recent output, from which a new daemon would rebuild the screen.
That cannot give back the exact screen: a mode a program set once at startup
is gone as soon as the buffer has wrapped. The host therefore runs the
terminal emulator itself, and a new daemon simply asks it for the screen. The
cost is a host that is less small and dull than planned: an emulator bug now
lives in the process that must not die. Its protocol with the daemon is
versioned separately from the client protocol, because a host started by an
old daemon must keep working with a newer one.

A host that ends on request keeps what its terminal holds, for the next
host of the session: when it is asked to close, and when it is told to
terminate, as when the machine shuts down
([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)).
It writes the history and the screen to a file as the bytes that would
print them again, text and the sequences that set colours and styles, and a
host that is given such a file hands it to its emulator before it starts
the program.

**An agent without its terminal, exists today for Claude Code, on trial.** The
host then runs the program through pipes instead of a pseudo-terminal, hands
what it prints to the adapter of `gypaete-agents`, and keeps the conversation
that comes of it instead of a screen
([ADR-0072](adr/0072-an-agent-can-be-a-conversation-that-gypaete-draws.md), and
[Conversations](#conversations)).

### Clients

- **Desktop** (`gypaete-desktop`, **exists today**): a GPUI application
  ([ADR-0004](adr/0004-gpui-for-the-desktop-ui.md)) showing the working
  trees of the repositories the daemon knows, and the sessions of the one
  that is chosen as tabs above their terminal
  ([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md)).
  A tab is a page, which holds one terminal or several side by side
  ([ADR-0063](adr/0063-a-tab-is-a-page-and-a-new-tab-opens-a-page-of-its-own.md)):
  each terminal is an agent or a shell, and a working tree holds as many as
  are opened in it. The
  `+` of a repository makes a worktree, for which a name is proposed, and
  starts the agent that is preferred in it
  ([ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md)).
  A task can be asked for: a branch and a command, typed in the
  window, start the command in the worktree of that branch. A repository is
  added by choosing a folder, found again when that folder was moved, and
  forgotten from its line; the branch of a worktree is given another name,
  and a worktree is removed. When the
  daemon is
  another build than the window, the window says so and offers to restart
  it, unless that daemon replaced the build of the window: the window then
  opens the build that is now where it was started from, on the session it
  shows, and closes; when no other build is there, it says that it is the
  one to open again. It closes when the daemon says that everything is
  being stopped. `--session` opens it on one session. A session whose host is
  another build than the daemon says so beside its tabs. A session that is
  stopped says so too, in a tab that is dimmed: a click on the tab starts
  it again, and so does Enter where its terminal would be, which says so.
  Going through the tabs or the list with the keyboard starts nothing, and
  closing a stopped session asks first, as closing one that runs does. Text
  is selected in the terminal
  with the mouse and copied, into the history as well
  ([ADR-0020](adr/0020-text-is-selected-by-each-client.md),
  [ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md)):
  what is selected is view state, of this window alone. It holds no state of its own
  beyond view state:
  closing the window ends no session, and the next window finds them all, and
  opens as this one was left: its size, the tab it showed, how tabs shared the
  screen and what was read.
  It has a light theme, which it opens with, and a dark one, and remembers
  the one it was left in. The terminals follow
  ([ADR-0026](adr/0026-each-client-says-the-colors-of-its-terminals.md)).
  Who draws the title and the buttons of the window is a setting: the desktop,
  Gypaete at the end of the tabs, or nobody. Without those of the desktop
  the window is moved by what is empty beside the tabs and by its name, where
  two clicks maximize it and a right click opens the menu the desktop has
  for it, and its edges give it another size. A desktop that draws none has
  the last word: the window then has buttons of its own. COSMIC leaves a
  tiled or maximized window at the size it had when its title comes or goes:
  a surface of one pixel, opened and closed at once and never drawn, has it
  lay the windows out again (`workspace/frame.rs`). Another setting
  stops all that moves in it.
  The zoom (`zoom.rs`) is one for the application, kept with the settings,
  and reaches all of the window
  ([ADR-0065](adr/0065-one-zoom-for-the-whole-window.md)). GPUI has
  none: sizes are written as they are at 100%, with the `px` of `zoom.rs` or as
  a `Px`, which multiply them, and `gpui::px` is only for what is measured on
  the screen already. The list keeps its width without zoom, and is folded
  while a zoomed window has no room for its words. A terminal multiplies its
  font by the zoom: the cells it
  measures in the next frame give it another grid, which its program is told
  as when the window is resized.
  The marble behind the list and the tabs, which is one stone, and behind a
  page that shows no terminal, is
  computed by `gypaete-marble`: a stone without edges, another one for each
  window, chosen among a few for the veins it has where they show, and of
  which a larger window shows more. It is drawn in squares, away from the
  UI thread, and only those that are missing. In a window less than 360
  pixels high the name of the window goes away and the tabs are less high.
- **Icon of the notification area** (`gypaete-tray`, **exists today**, on
  Linux): an eye that is open while the daemon runs, and closed when none
  does. Its red globe is larger while agents work, larger still from three,
  and largest while one waits for the user, when its two lids are no more
  than lines around it. The window has the same eye next to its name
  ([ADR-0022](adr/0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)).
  A click opens its menu, and no window. The menu has a line for each
  session whose agent waits, which opens the window on that session, then
  "Open Gypaete", "Restart Gypaete" and "Stop everything". While a window is
  open, the line of a session leads that window to it, and "Open Gypaete" is
  "Hide Gypaete", which closes the window
  ([ADR-0040](adr/0040-each-window-says-that-it-is-open.md)). The icon knows
  of a window by the socket it has while it is open, on which the window
  says which session is looked at and whose questions are shown. The icon sends
  the notifications of the desktop that are about a session, whether a window is open or not, takes them back once they are of
  no use, and opens the session of the one that is clicked on
  ([ADR-0045](adr/0045-the-icon-sends-the-notifications.md)).
  An agent whose work is being reviewed is not said to be done: "was
  reviewed" is said once the review is over, and a reviewer is never news
  ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)).
  Restarting runs
  the program of
  the icon again, as the build that is installed where it was started from;
  that one replaces the daemon by the daemon of its build, and the windows
  of the build before open again by themselves when they can. Stopping
  stops every session, the daemon, the windows and the icon: the sessions
  are kept, and the next window lists them as stopped. The icon counts the
  sessions that run, not those that are stopped. The window starts the
  icon when it opens, unless it is given `--no-tray`; there is one icon per
  runtime directory, and it becomes the build of the window opened last. It
  counts, lists and tells what happens on the paired computers too (see
  [Other computers](#other-computers)). It
  starts no daemon: the kernel tells it when the socket of one appears. It
  speaks the StatusNotifierItem protocol on the session bus, and leaves
  when that bus is gone. The eye blinks when its menu is opened, and by
  itself after two to eight minutes, another time each time: the same blink
  as that of the eye next to the name of the window, which both take from
  `gypaete-eye`. Each of the eight steps of the lids is a drawing with a name
  of its own, since an area remembers what a name looked like. This is the
  one timer of the icon, and it observes nothing. There is none while the
  eye is closed or no notification area is there. The setting that stops
  what moves in the window stops the blink too: the icon reads it when it is
  about to blink, and once it finds it off it waits for the next thing that
  happens to it rather than for another time.
- **Android** (`phone/`, **exists today**): a Kotlin and Jetpack Compose
  application on top of the shared Rust client core
  ([ADR-0008](adr/0008-android-client-on-shared-rust-core.md)). Kotlin draws
  and passes on what is pressed. The crate `gypaete-phone`, which it loads as a
  library, follows the computers, says what waits, lays out the conversation of
  an agent, and holds the emulation of
  the terminal that is shown, of which it gives the rows that changed. The
  link runs in the same process, and only while the application is seen
  ([ADR-0070](adr/0070-a-phone-runs-the-link-in-its-application-and-is-paired-by-a-code-it-reads.md)).
- **CLI** (`gypaete`, **exists today**): `list`, `new`, `attach` and `close`
  for sessions, `repo` and `worktree` for repositories and their worktrees,
  `ready` for an agent to say that its worktree can be merged.
  `gypaete attach` shows a session in the terminal it is run from and leaves
  it running when detached; a session that is stopped is started again
  first. `gypaete list` says which sessions are stopped, and `gypaete close`
  forgets one as it ends one that runs. For agents, `gypaete hook` is what
  their hooks run to report what they do (see
  [Status from hooks](#status-from-hooks)). `gypaete --computer <name>`
  runs `list`, `new`, `attach`, `close`, `repo`, `worktree` and `daemon
  stop` or `restart` on a paired computer, through the link; it sends no
  variable and no directory of this computer, and refuses what only the
  agent of a session of this computer types. `gypaete pair` and `gypaete
  computer` are the commands of `gypaete-link`.
- **Link to the other computers** (`gypaete-link`, **exists today**, on
  Linux): see
  [Other computers](#other-computers).
- **Voice** (`gypaete-voice`, **exists today**, on Linux). It speaks to no daemon and to no
  other computer. `gypaete voice try` runs `pw-record`, or `arecord` where
  there is none, from the moment its user presses Enter until they press it
  again, five minutes at most; it asks that program to end, and ends it after
  a second if it did not. The samples stay in memory until each model wrote
  them. `gypaete voice keep` is the exception, asked for by name: it writes what
  was read aloud in `voice/sentences` of the data directory, in files of their
  user only, and `gypaete voice measure` gives them to the models again to
  count the wrong words. What a model wrote for the window is put right with
  `voice/corrections` before it is told. When a dictated message was corrected
  before it was sent, the window hands both texts to `gypaete-voice learn`, on
  its input, which keeps the pairs of words of code that changed. The models run in the process, by transcribe.cpp, on a graphics card
  if there is one and on the processor otherwise. The network is used by
  `gypaete voice download` alone, over HTTPS, for the files of the list that
  is in the program: one that is not the file of the list, by its size or its
  SHA-256, is thrown away.
  The window runs it for three things, and reads what it says, one JSON object on
  each line: `list` for the models, `fetch` for a download, and `serve`, which keeps a
  model in memory and is told on its input when to open the microphone, when to
  close it and write, and when to forget. It closes the microphone and ends as soon as
  that input does, which is when the window goes away, and after ten minutes without
  a word. The text goes from there to the terminal as what is pasted does: a daemon
  knows nothing of the voice.

All of them use `gypaete-client`, a Rust library that implements the
connection, the protocol and the synchronization of state (**exists
today**). Writing that
logic once is the reason the Android application is a thin UI over Rust rather
than a separate implementation.

### Files of a running daemon

**Exists today.** A daemon is identified by its runtime directory:
`$GYPAETE_RUNTIME_DIR` if set, else `$XDG_RUNTIME_DIR/gypaete`, else
`$XDG_STATE_HOME/gypaete/run`, else `~/.local/state/gypaete/run`. Gypaete
creates it readable by its owner only.

| File | What it is |
|---|---|
| `daemon.sock` | The socket clients connect to. |
| `daemon.lock` | Locked by the daemon for as long as it runs, which is what makes it one per directory. Holds its process identifier. |
| `daemon.starting` | Locked by a daemon while it starts, so that a client waiting for one knows when it is ready. |
| `daemon.log` | What a daemon started by a client logs, and its hosts with it. When a daemon is started and the log is larger than 1 MiB, it becomes `daemon.log.old`, in place of the one before. |
| `next-session` | The number of the next session. Sessions are numbered from 1 and a number is never used twice: where this file was lost, as after a restart of the machine, the next number is above those of the sessions that are kept. |
| `hosts/<session>.sock` | The socket of a session's host. The host removes it when it ends; a daemon that finds nobody listening on one at startup removes it too. |
| `agents/<session>/` | What the agent of a session was started with: for Claude Code, `claude-settings.json`, the settings that hold its hooks. For any session, `setup-failed` says that what sets its worktree up failed, and that its program never ran. Removed when the session is closed, and by the next daemon for a session that ended without one. |
| `tray.lock` | Locked by the icon of the notification area for as long as it runs, which is what makes it one per directory. |
| `tray.next` | Where an icon that finds another one in its place leaves the path of its program, for a moment: the one that is there takes it, and becomes that program when it is another build. |
| `tray.log` | What an icon started by a window logs. Put aside as `tray.log.old` like the log of the daemon. |
| `tray.memory` | What an icon that starts again leaves to the program it becomes, for a moment: what it had told, and the notifications it shows. |
| `windows/<process>-<n>.sock` | The socket of a window that is open, on which the icon asks it to hide or to show a session, and the window says which one is looked at. The window removes it when it closes, and the icon removes that of a window that crashed. |
| `icons/` | The drawings of the icon, which the notification area is told to look for there. Written by the icon when it starts. |
| `link.sock` | The socket on which `gypaete pair`, `gypaete computer` and the window ask the link to pair, to accept or not, to forget a computer, to say what it is connected to, and to stop. The git of the daemon fetches through it from a paired computer. One line of JSON a request. |
| `git/git-remote-gypaete` | A link to the `gypaete` program, made by the daemon: the helper by which git fetches from a paired computer. |
| `link.lock` | Locked by the link for as long as it runs, which is what makes it one per directory. Holds its process identifier. |
| `link.starting` | Locked by a link while it starts, so that a client waiting for one knows when it is ready. |
| `link.log` | What a link started by a client logs. Put aside as `link.log.old` like the log of the daemon. It names computers, never their keys. |
| `computers/<name>/daemon.sock` | One for each paired computer, made by the link: a client connects to it as to a daemon, and is carried to the daemon of that computer. Removed when the computer is forgotten and when the link stops. |

The program of every session is given two variables: `GYPAETE_SESSION`, the
identifier of its session, and `GYPAETE_RUNTIME_DIR`, the directory of the
daemon that started it. They are how what runs inside a session, the hooks of
an agent first of all, finds its way back. A session started in a repository
the daemon knows is given two more: `GYPAETE_REPOSITORY`, the main working
tree of that repository, and `GYPAETE_WORKTREE`, the worktree it was started
in. A session that is not in such a repository does not have them, even when
whoever asked for it does.

### Files that outlast a daemon

**Exists today.** What must survive a logout is in a data directory, which is
not the runtime directory: `$GYPAETE_DATA_DIR` if set, else
`$XDG_DATA_HOME/gypaete`, else `~/.local/share/gypaete`. A relative
`GYPAETE_DATA_DIR` is read from the directory the daemon is started in.
([ADR-0018](adr/0018-git-is-the-record-of-worktrees.md))

| File | What it is |
|---|---|
| `repositories.json` | The repositories the daemon was told about: a name and the path of the main working tree, for each, in the order of the list, and the names of its other worktrees in theirs. For each, the commits of its history that have no parent, asked of git once, which is how another computer finds the same repository (ADR-0052). Also whether its work is reviewed, whether leaks are looked for, and whether its worktrees are merged by pull request ([ADR-0065](adr/0065-a-repository-can-have-its-worktrees-merged-by-pull-request.md)). Written beside itself and renamed, so that it is never read half written. |
| `theme` | The theme the window was left in, `light` or `dark`. Written by the window, not by the daemon. |
| `list` | The width the user gave the list of the window, in pixels, and `folded` when it was left folded. Written by the window, not by the daemon. |
| `settings` | Who draws the title and the buttons of the window (`frame desktop`, `own` or `bare`), whether anything moves in it (`animations on` or `off`), whether the remotes are fetched (`fetches on` or `off`), whether Claude Code is started without its terminal (`agents-in-terminal off` or `on`), the computers where the user was told that nothing looks for leaks (a line `knows-no-scanner loft` for each, without a name for this one), and the zoom in percent (`zoom 125`). Written by the window, not by the daemon, once a choice is made. |
| `window.json` | How the last window was left: its size and whether it filled the screen, the tab it showed, or that it showed the page of a project or that of all projects, whether topics are a board there, whether the conversation was put away from it and its width, the tabs that were looked at, the pages of each working tree in their order, which turns of agents were read, of which commits the changes were opened, the comments on them that were not sent, the answers to questions that were not, those to what is written in the files of the projects, what was found by trying what their topics have to try, which review in words was on the screen last, and the points of reviews the user said do not matter. Written by the window, not by the daemon, half a second after one of them changed and when it closes. Written beside itself and renamed. What cannot be read of it is as if it were not there. |
| `repositories.lock` | Locked while that list is changed, so that two daemons sharing the directory do not lose each other's change. |
| `agents.json` | Which agents the user wants offered where one is started, and which one is preferred ([ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md)). Not there until a choice is made. Written beside itself and renamed. A file that cannot be read is left as it is: the agents are not listed until it is dealt with. |
| `leaks.json` | Whether leaks are looked for at all, before a merge or a push. Not there until a choice is made; they are then. Written beside itself and renamed. |
| `ready.json` | The worktrees that were said to be ready to be merged ([ADR-0028](adr/0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)): the path of each, the commit it was said of, what was done, the session it was said from, and the card of its author for the user ([ADR-0059](adr/0059-a-review-in-words-tells-what-was-checked-from-what-is-claimed.md)), cut at 1200 characters a heading; and where its review is ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)): its step and round, the commit it read, its reviewer and its author, the verdict, with each point and what the author answered, and the commit the user agreed to merge once it is reviewed, with its repository and worktree ([ADR-0064](adr/0064-merge-waits-for-the-review-at-work-unless-asked-not-to.md)). Written beside itself and renamed, under the lock `ready.lock`. A file that cannot be read is left as it is: nothing is shown as ready until it is dealt with. |
| `projects/<repository>/setup.json` | The lines of the page "Setup" the user said are not for that project. Written beside itself and renamed, under the lock `setup.lock`. One of a later version, or that cannot be read, is left as it is. |
| `projects/<repository>/setup`, `teardown`, `check`, `review`, `areas` | What the user keeps on this computer only of the files of `.gypaete/`. Each is used when the main working tree has none of that name, whatever it is there; `setup` and `teardown` go together, from one place or the other. They are written only from the worktree where an agent wrote them, once the user was shown all of it; one that is no longer used stays as `<name>.before`. |
| `projects/<repository>/own.json` | The first commits of the project those files are for. They are not used for a repository that has none of these commits: it took the name or the place of the other. |
| `projects-forgotten/<repository>/` | What was in `projects/` for a repository that was forgotten, so that another one of that name does not run its scripts. |
| `sessions/<runtime directory>/auto.json` | The auto-mode of each repository ([ADR-0070](adr/0070-auto-mode-starts-topics-in-batches-and-merges-them.md)): the topics that were ticked and are left, what their agents run with, the batch and its step, each topic that was started with its worktree, its session and why it is held, and the most topics of a batch where the user chose. The environment its sessions are started with is not kept: another daemon uses its own. |
| `pull-requests.json` | The pull requests that were opened from here ([ADR-0065](adr/0065-a-repository-can-have-its-worktrees-merged-by-pull-request.md)): the path of each worktree, the number of its pull request, and the commits whose failure its agent was told of, by the daemon or by the user. Written beside itself and renamed. A file that cannot be read is left as it is: no agent is told of a failure by itself until it is dealt with. |
| `worktrees/<repository>/<worktree>/` | The worktrees Gypaete created. They hold work that may not be committed, which is why they are not in the runtime directory. |
| `sessions/<runtime directory>/sessions.json` | What it takes to start each session of that runtime directory again ([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)): the command that was asked for, the directory, the agent and its conversation, the last title. The directory is named after the path of the runtime directory, with `%2F` for each `/`, so that two daemons that share a data directory keep their sessions apart. For the user alone, like its directory: the arguments of an agent hold what was asked of it. Written beside itself and renamed. A file that cannot be read is put aside as `sessions.json.unusable`, and the list starts empty. |
| `dry-run.jsonl` | The worktrees that the user merged, one JSON object a line, the oldest first ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)): when, the repository and the worktree, the commits it goes from and to, how many files and reviews, whether the check ran on it, and whether it would have gone without the user by the rule that is tried, or why not. Only added to, under the lock `dry-run.lock`. Nothing in Gypaete reads it. |
| `sessions/<runtime directory>/asked.json` | What the user typed in each session of a worktree, the last 200 requests of each, and the request a handover carried, for the reviewer of that worktree ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)). What Gypaete typed there itself is left out. For the user alone. Forgotten with its session. |
| `sessions/<runtime directory>/questions.json` | What agents ask, the answers, the points to follow ([ADR-0043](adr/0043-what-waits-for-the-user-is-kept-in-one-panel.md)), and the sheets they tell ([ADR-0049](adr/0049-an-explanation-is-told-on-a-sheet-beside-the-terminal.md)), and what the user answers to what the files of a repository leave to them. For the user alone. Written beside itself and renamed, before the daemon says that it has what it was given. A file that cannot be read is put aside as `questions.json.unusable`; an entry that cannot is left out alone, and is no longer there once the file is written again. |
| `sessions/<runtime directory>/proposals.json` | The sessions agents proposed and the user did not start or dismiss yet ([ADR-0061](adr/0061-what-waits-for-the-user-is-kept-on-disk.md)), with the repository and the worktree of each, and the dismissals their agents are not told of yet, nor of the proposals that went away because an agent came on their topic first. For the user alone: it holds what agents are to be asked. When that session is closed they wait in the main working tree of its repository, and are no longer told to anyone. |
| `worktree-topics.json` | The topic an agent was last started on in each worktree, by the path of the worktree, for it to belong to that topic whatever its branch is called. Forgotten with the worktree. Written beside itself and renamed. |
| `sessions/<runtime directory>/handovers.json` | The requests handed over from one agent to another ([ADR-0038](adr/0038-a-request-goes-to-the-agent-on-its-subject.md)), and the step of each: held, given, or lost. A daemon that starts holds again those not written. For the user alone. |
| `sessions/<runtime directory>/<session>.terminal` | What the terminal of a session held when its host ended on request: its history and its screen, as the bytes that print them again. For the user alone. Removed when the session is closed, and before a new session is given the same number. |
| `sessions/<runtime directory>/<session>.conversation` | What was said in a session that is a conversation ([ADR-0072](adr/0072-an-agent-can-be-a-conversation-that-gypaete-draws.md)). Added to as the conversation goes on. For the user alone. Removed when the session is closed. |
| `trusted.json` | The folders whose files the user said can be trusted, before an agent runs there without its terminal: the main working tree of a repository, for all its worktrees. Written beside itself and renamed, under the lock `trusted.lock`. |
| `sessions/<runtime directory>/together.json` | The worktrees that are being merged together ([ADR-0044](adr/0044-worktrees-are-merged-together-once-tested-together.md)): the commit of each, where the main branch was, what was put together, which step it is at, and the sessions of the tests and of the agent that repairs, and the review of what it repaired. The next daemon goes on from there. |
| `together/<repository>/merging..together/` | The folder where they are put together: a worktree on no branch, which is there for as long as the merge lasts. No branch can have that name. |
| `voice/` | The models that write what is said, each under the name of its file once all of it was checked, and `.part` until then ([ADR-0069](adr/0069-gypaete-writes-what-is-said-to-the-window.md)). |
| `voice/sentences/` | What `gypaete voice keep` recorded, a WAV file and its text for each sentence. Made only by that command, readable by its user only. |
| `voice/corrections` | What is put right once it is written: a line for each pair of words, what is heard and what is meant, with a tab in between, 500 at most. Learned from what the user corrects in a conversation, readable by its user only. |
| `computer.key` | The secret key of this computer for the link ([ADR-0051](adr/0051-two-computers-are-paired-by-a-code-shown-on-both.md)): 32 bytes, made the first time the link runs, for the user alone. A key that others can read, or that is a link to another file, stops the link. |
| `computers.json` | The paired computers: for each, its name, its key, when it was paired and last connected, and its last addresses, the last that worked first. Also whether this computer accepts them, its port (7393 by default), the addresses it binds, whether it uses the local network, whether it is reached from anywhere, its relays, and those each computer said it is at. Written beside itself and renamed, under the lock `computers.lock`. One that others can change, or that cannot be read, lets nobody in and reaches nobody until it is dealt with. |

One file is read elsewhere, and never written: `gypaete/private-words` in
`$XDG_CONFIG_HOME`, or else `~/.config`, the words the user does not want in what
is pushed.

### Threads

**Exists today.** The daemon, the hosts and the client library use plain
threads and blocking input and output, with no asynchronous runtime. In each
process one thread owns the state and handles events one at a time, taken
from a bounded queue: a request, a message from a host, a connection that
ended. Each connection has a thread that reads and a thread that writes.
Nothing polls and nothing wakes up on a timer. The daemon has two more
threads, one that writes the list of the sessions it keeps and one that
writes what agents ask: the thread that
owns the state is on the way of every key that is typed, and never waits
for a disk.

A peer that stops reading is never waited for. What is sent to it goes to a
bounded queue, and a peer whose queue is full is disconnected: a stuck client
cannot slow down the daemon or the other clients, and it gets the current
screen again when it reconnects. A daemon that stops gives what it queued
one second to be written, so that its clients hear what became of each
session before they are hung up on.

## Protocol and transports

There is one protocol, defined in `gypaete-proto`, and two transports:

- **Local, exists today:** a Unix domain socket in the daemon's runtime
  directory, which only its owner can enter. A named pipe on Windows is
  planned.
- **Remote:** an iroh connection
  ([ADR-0007](adr/0007-iroh-for-remote-transport-and-pairing.md)). For two
  computers of one user, **exists today**: a program of its own,
  `gypaete-link`, on each computer, carries the socket of the daemon over iroh
  (see [Other computers](#other-computers)), and the window holds one
  connection per computer
  ([ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md)),
  and names what it keeps by its computer
  ([ADR-0052](adr/0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md));
  the computers are paired by a code shown on both
  ([ADR-0051](adr/0051-two-computers-are-paired-by-a-code-shown-on-both.md));
  and each merges into its own main branch, the two following each other
  over the link
  ([ADR-0053](adr/0053-each-computer-merges-into-its-own-main-branch.md),
  [Main branches of two computers](#main-branches-of-two-computers)). A phone
  does the same with a link inside its application
  ([ADR-0070](adr/0070-a-phone-runs-the-link-in-its-application-and-is-paired-by-a-code-it-reads.md)).

The messages are the same on both. A feature that works locally works remotely
without extra code, and remote access cannot become a second-class path that
rots.

**Exists today:**

- **Wire format**
  ([ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md)).
  Messages are Protocol Buffers, each preceded by its length on four bytes,
  and limited to 16 MiB. The schema is
  the `.proto` files of `crates/gypaete-proto/proto/`, one by subject, of which
  `gypaete.proto` holds the handshake; the rest of the code base sees Rust
  types of our own, not the generated ones. A connection opens with a
  handshake in which each side names itself and its version, as in
  `gypaete 0.3.0 (09946d5)`, and the protocol versions it speaks, because
  clients and daemons are upgraded independently: a phone application updates
  on its own schedule, and a daemon on a VPS may lag behind the desktop. The
  schema grows by adding fields and messages, which an older peer ignores.
  In its answer the daemon also tells which build of its program it is, and
  which builds it took the place of. A host tells the daemon which build it
  is the same way. The build is told by the file of the program, or by the
  package it is in, which Nix makes again at each commit of the same programs.
  A request that the daemon does not know is answered
  "unsupported"; from another computer, the client library makes of it an
  error that names that computer and its version.
- **What a client receives of a terminal**
  ([ADR-0015](adr/0015-clients-pull-grid-updates.md)). Not the bytes the
  program wrote, but the screen: the rows that changed since the last frame
  that client got, with the cursor and the input modes. A row that ends
  where the screen cut a line says so, which is what lets a client copy
  that line as one. A client asks for its next frame and is answered when
  the screen differs from what it has. A client that draws slowly therefore
  skips states instead of falling behind, and one that connects late gets
  the exact current screen. The screen is that of the client: the last
  lines, or the part of the history it scrolled back to. It says which lines
  those are, by numbers that stay theirs in the history, and a client can ask
  for the text of others, which it does to copy what is selected and not on
  its screen
  ([ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md)).
  Keys and mouse
  events are turned into bytes by the client, with the input modes it was
  sent.

Besides requests with replies, a client can subscribe to the list of
sessions, and is then told when one appears, changes or goes away. A client
attached to a session is also told when the program rings the bell or copies
to the clipboard. One request does not come from a user: an event that the
agent of a session reports about itself, which the daemon hands to the host
of that session. One that arrives while the session is still being started
waits for it: the program of a session runs before the daemon has heard of
its host. Repositories are added, listed and forgotten, and worktrees
listed and removed, by requests with replies; a worktree is created by the
request that starts a session in it, and that request can leave the branch
for the daemon to name. `ProposeWorktree` asks for a name nothing has, to
put to the user first. `ListChanges` tells which files changed in a worktree,
and `ReadChange` the lines of one of them, part by part; `CommitChanges`
commits those that are not committed. `ReadOverview` tells a repository at a
glance: its branches, how many commits each day had, its README
([ADR-0065](adr/0065-a-project-opens-on-a-page-of-its-own.md)) and the files of
its [topics](#topics). `ReadDecisions` tells what the files of a repository leave to
the user to [decide](#topics), and `ReadDecisionDocument` the document of one of
them. `Setup` tells what is [set up](#in-the-window) in a repository, and settles a
line of it or marks a version. `NextActivity` is answered once what an agent is doing is
no longer what the client has seen. `TellAgent` hands
the agent of a session a message of its user, if it is at rest. The branch of a
worktree is given another name by
`RenameBranch`, and `RelocateRepository` tells where a repository is now
that its directory was moved. `MoveRepository` puts a repository before
another one in the list, or last, and `MoveWorktree` does the same for a
worktree among those of its repository. `MarkReady` says that a worktree can be
merged, `UnmarkReady` takes it back, and `MergeWorktree` merges it and
removes it. `Together` is what is asked about several of them: which can be
merged at once, to do it, to give it up, to have an agent repair, to agree to
what was repaired, and to have the script that runs the tests written; a
`MergedTogether` event tells that they are. `LookForLeaks` asks what a merge or a
push of a worktree would add that should perhaps not leave the computer,
`SetLeaks` has that looked for or not, and `ReadLeakSettings` tells how it is. `PushBranch`, `PullBranch` and `FetchRemotes` are what goes on
with the remotes, and `PullRequestRequest` what goes on with the pull request of a worktree,
in a repository where `SetPullRequests` turned it on. `UpdateWorktree` has the agent of a worktree that was ready, and
that a merge made late, asked to take in what was merged, when it is its
turn, and `LeaveWorktree` takes it out of that line, or all those of the
repository; what a listing says of each worktree says where it is there. `Propose` puts a session to start to the user, which is then
part of what is told of the session it comes from, with the agent, the model
and the effort it would run with; a session is created from it by its number,
with those or with what the user chose instead, and `DismissProposal` forgets
it, and has the agent that proposed it told so, with the reason the user gives
if any: a daemon of before ignores the reason and tells nothing. `ListAgents` says which models and efforts there are to choose from. `HandOver` passes a
request of the user on from one session to the agent of another, which the
daemon holds until it can write it, and tells of in both sessions;
`EndHandover` withdraws it, or puts away one that is over. A proposal says its topic, whether it is to be beside what is on it, and who is there; a daemon of before ignores the first two and refuses nothing. A client that subscribed is told
when the daemon changed its repositories or their worktrees, and when the
agent of a session in a repository ends its turn, without being told what
changed: it asks for the list again.

The agents that can be started by their name are listed by `ListAgents`,
for a `PATH` the client gives: which are installed, where, which the user
wants offered and which one is preferred. `SetAgents` replaces that choice,
and clients that subscribed are told that it changed
([ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md)).

Two requests are about the daemon itself. `StopDaemon` stops it and leaves
the sessions to the next one
([ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md)). `Quit` stops
everything: the daemon first tells the clients that subscribed, which is
when a window closes, then asks every host to end and starts no session,
answers once the hosts are gone, and stops
([ADR-0022](adr/0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)).
The sessions are kept, stopped. `StartSession` starts one of them again,
and answers with the session once it runs
([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)).

The protocol between the daemon and a host has the same framing and
handshake, and its own version number.

### Other computers

**Exists today**, on Linux
([ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md),
[ADR-0051](adr/0051-two-computers-are-paired-by-a-code-shown-on-both.md)).
`gypaete-link` runs once per runtime directory. A client that needs it and
finds no `link.sock` starts it, as it starts a daemon; it outlives that
client.

- **One endpoint.** The link binds one iroh endpoint, without address lookup
  on the Internet, and without relay unless the user said so (below). It accepts on UDP port 7393 of
  every interface (`port` and `bind` in `computers.json` change that) while
  a computer is paired and accepting is on, while the page "Computers" is
  shown and accepting is on, or while a pairing waits.
  Otherwise it binds a port the system chooses, on which nothing can be
  asked of it, only to dial. A change of the list binds it again, except
  while a pairing runs. Each connection holds the socket of the endpoint:
  once an endpoint is closed, the link drops the connections it kept and
  waits, for 2 seconds at most, until those it follows are gone, so that the
  port is free when it binds again. A link that stops lets go of its port
  before its lock, for the one that takes its place.
- **A port that is held**, by a link that is not quite gone or by another
  program, is tried again after 50 ms, then after waits that double, ten
  times over some fifty seconds, and at any event meanwhile; then only when
  the list changes, or when `gypaete computer accept on` asks. The link says
  so in its status until it accepts. After 750 ms it binds a port the system
  chooses, to reach the others meanwhile, and keeps it, with the
  connections it dialed, until its own port is free.
- **Offline** (`offline` in `computers.json`,
  [ADR-0062](adr/0062-the-computers-are-kept-on-a-page-of-the-window.md)).
  The link closes every connection with a code that says so, binds no
  endpoint, and so sends and listens to nothing on the network; it reaches
  nobody, and refuses to pair. The choice of accepting is kept for when it
  is left, which binds the endpoint again.
- **The gate.** What comes through a relay with a key that is not in the list
  is dropped before the handshake (below). After the handshake of QUIC, and
  before any byte reaches the link, a connection for `gypaete/link/1` or
  `gypaete/link/2` whose key is not in the list, or is marked `disconnected`
  there, is closed with a code that says which, and one for `gypaete/pair/1`
  when no pairing waits, or for `gypaete/pair/2` when no page takes it, or
  when it comes through a relay. The list is read again for each
  connection, and when it changes the connections of a computer that left it
  are closed at once, with a code that tells the other computer that it was
  forgotten, and so are those of a computer that is disconnected, with its own
  code. A disconnected computer is not dialed either, until it is connected
  again; pairing it again connects it again.
- **Accepting.** Each stream of a computer that is let in is a client of the
  daemon of this computer, which the link starts when none runs. A client
  whose `Hello` says `waits_for_daemon` has none started: the link waits
  until one runs, which the kernel tells it, or until the client leaves. The
  icon asks for that, and so does the daemon that
  [follows the main branches here](#main-branches-of-two-computers), since
  both are always there: they would bring back what "Stop everything" stopped
  on another computer. The window and the commands do have one started. A link
  built before
  2026-12-26 does not know the field, and still starts a daemon for it. The link
  reads the `Hello` of the client, gives it to the daemon, then the message
  `ComesFrom` with the name of the computer, then joins the two. The daemon
  takes `ComesFrom` only as the first message of a client, logs it, and from
  then on starts the programs of that client with its own variables and its
  own `PATH`: what came from another computer has no meaning here.
- **Dialing.** For each paired computer the link listens on
  `computers/<name>/daemon.sock`. The first client that connects there makes
  it dial, with the addresses of the list and those heard on the local
  network, for 10 seconds at most. When both use relays, the first second is
  for these addresses alone, the next two add the relay where the other
  computer last was, and the 10 seconds that follow all those it told, for it
  may have gone to another one meanwhile; later clients share the connection, one
  stream each. A dial ends when the endpoint closes under it: the port would
  be held for as long as it lasts, and whoever dials here refused without a
  reason. A client whose connection is lost is hung up on. One that
  comes as the other end closes the shared connection, before this one knew
  it, is dialed for once more. When the
  other computer refused, the client is told why in words, in the reply to
  its `Hello`: that it does not know this computer, that it forgot it, that
  it does not answer. The link says that it refused until it answers
  again: a connection is made before the refusal comes, and the window does not
  dial again for that, nor for the connection its own dial made. The address
  that worked is kept first in the list. Who
  waits for a dial that fails is told the same, and does not dial again; and
  the list is looked at once more after it, for a computer that was forgotten
  meanwhile.
- **From anywhere**
  ([ADR-0068](adr/0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md),
  [ADR-0069](adr/0069-one-relay-at-a-time-and-what-a-refused-stranger-can-see.md)).
  With `anywhere` true in `computers.json`, while this computer accepts, is
  not offline and has a computer paired, the endpoint is bound with relays;
  in any other case it has nothing that could contact one. A change of it
  binds the endpoint again, and the computers that were connected are dialed
  again at once.
  `relays` in the same file is the list, in order, when it is not the four
  public ones. iroh has one of them at a time: the first that lets this
  computer in within 10 seconds. One that is lost for 3 seconds is left for
  the next; the connections through it are closed, because iroh would keep
  them for 30 seconds and send any new one the same way. One that hangs up
  three times in a row, each less than 30 seconds after it let this computer
  in, is left too, and not contacted until the first is tried again. While another than
  the first is used, or none, the first is tried again when an address of
  this computer appears, and after 1, 2, 4 minutes and so on, then every 64
  minutes: from an endpoint for that alone, so that the one that is used is not
  left for one that does not work. When none works, the list is tried again after the
  same waits, which begin again at one minute each time a relay that had worked
  for 30 seconds is lost.
  The two computers of a connection each open a stream that goes one way,
  and write on it `{"relays": [...]}`: the relay they are at, then the
  others of their list; again when it changes; empty when they use none.
  Pairing says the same. Each keeps what the other said in `computers.json`,
  written every 10 seconds at most for each computer. A relay
  the other named is dialed there only with TLS, and not when its address is
  of this computer or of a private network, unless the list of the user has it;
  a public name that leads to such an address is not noticed.
  A link that comes to a relay, or whose list changes, also dials the paired
  computers that are not connected, once, so that they know; a connection no
  client uses is closed after 10 seconds. A link of an earlier version
  ignores that stream, tells nothing, and is reached at its addresses only.
  The names of relays are asked of the DNS of the system alone: iroh by itself
  turns to public ones when that one fails.
  A relay names the key of who comes before the handshake: one that is not
  paired gets no answer, not even a refusal, and the log says so once a minute
  at most. One that is listed while it dials is heard at its next packet. A
  computer is thus not paired through a relay, unless this one still has it in
  its list, and a stranger who comes that way does not end a pairing that waits.
  The local network is announced no relay, and no address that is not one of
  the interfaces of this computer; nor does the line of a pairing hold any.
- **The local network.** With `local_network` on, which is the default, the
  link listens there by mDNS under the service `gypaete`, and announces
  itself under its key while it accepts. It asks the network every 5
  seconds at least, not every 0.7 as swarm-discovery would. What it hears of
  a paired computer is used when it dials and said in its status: its
  addresses alone, for anybody there can announce anything under its key. iroh
  itself is told nothing of what is heard. One that
  is paired with none listens only while its page is shown or it waits to be
  paired. The announcement carries as user data `gypaete-page:<host name>`
  while the page is shown, or `gypaete-pairing:<secret>:<host name>` while a
  line is, and the status lists as `pairable` the computers that are not
  paired and announce either: the first are asked by their key, the others
  joined with the line made of their key, their addresses and that secret. An
  announcement that ends is not heard: the computer stays listed until the
  lookup lets it expire, some twenty seconds later. The rest is ignored. A
  computer that is heard and does not answer is said to be probably behind its
  firewall. The tests turn the local network off, so that nothing is sent
  beyond the computer they run on.
- **Pairing by a line** ([ADR-0051](adr/0051-two-computers-are-paired-by-a-code-shown-on-both.md)): `gypaete pair` opens
  the endpoint for two minutes and shows `gypaete-pair:<key>@<addresses>#<secret>`,
  the secret being 16 random bytes. `gypaete pair with <line>` dials the key
  at those addresses. The joining end sends the secret and the SHA-256 of a
  random number of 32 bytes; the asked end checks the secret, sends its own
  number, and the joining end then reveals its number, which has to match
  what it sent. Both show six digits computed from the two keys and the two
  numbers. A line with another secret ends the pairing, so that nobody gets
  a second try; one attempt is taken at a time. Each end keeps the other
  only once both said yes, under the name the user gave or the host name of
  the other.
- **Pairing from the page**
  ([ADR-0067](adr/0067-two-computers-see-each-other-while-their-page-computers-is-shown.md)).
  A window that shows the page "Computers" holds `show` open on `link.sock`;
  hanging up ends it. The link then takes requests over `gypaete/pair/2`,
  which is the exchange above without a secret, one at a time, and tells the
  window of each under a number, which its answer repeats: a late yes says
  nothing of the next one. A key that was refused, and every key after three
  requests without a yes, is turned away by the gate until a page is opened
  again; after three, the computer also stops announcing itself. `request`
  asks the computer of a key. When two computers ask each other at once, one
  request goes on: the one that gets through, or that of the lower key.
- **Its control socket**, `link.sock`, takes `status`, `watch`, `reload`,
  `pair`, `join`, `show`, `request`, `accept`, `offline`, `anywhere`,
  `disconnect`, `connect`, `forget` and `stop`. All from `accept` to `forget` change
  `computers.json` as `gypaete computer` does, and are answered once the
  link read it again. `watch` answers with the status, again each time it
  changes: the name of this computer, the build and the version of the
  link, whether it is offline, whether it wants to accept and whether it
  does, on which addresses, why it cannot, whether the others see it, whether
  it is reached from anywhere and at which relay it is, the computers that can
  be asked to pair, and for
  each paired computer whether it is connected each way, directly or through
  a relay, heard on the local network, disconnected, or refused, which is what the window shows.
- **Replaced with the daemon.** The link says its build as the daemon does
  ([ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md)). Restarting
  the daemon also replaces a link of another build by the `gypaete-link`
  beside the program that restarts: it is stopped, its lock waited for, and
  the new one started. The connections to the other computers end for a
  moment.
- **The autostart entry** of the desktop, `gypaete-link.desktop`, is written
  at each pairing and each time the link starts with a computer paired, so
  that the other computer reaches this one when no window was opened. It
  runs the `gypaete-link` of the `PATH`, as the `PATH` names it, or else the
  program that writes it; one that runs another program is written again,
  unless it was turned off (`Hidden=true` or
  `X-GNOME-Autostart-enabled=false`). Not when the runtime or the data
  directory is not the user's, whatever variable says where they are: such a
  link is a trial, and the entry would start the link of the user.
- **In the window**
  ([ADR-0052](adr/0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md)).
  The window follows `watch` on `link.sock`, and waits by inotify for the
  socket when no link runs; it starts the link itself only once a computer
  was paired, when `computers.json` exists. It holds one connection per
  paired computer, through `computers/<name>/daemon.sock`, and names what another computer tells by
  it: sessions `desktop/4`, repositories `desktop/gypaete`, what is in no
  repository there `desktop/`. Daemon names never hold a `/`, so this
  computer is what has none. What the window starts can be started on any
  computer that has the repository: the names it sends say which, and the agents
  offered are those its daemon listed. The numbers of questions, proposals, handovers,
  sheets and follow-ups of another computer carry a mark of 16 bits from its
  name, above bit 48. Each request goes to the daemon of the names it
  carries, bare, and no environment, `PATH` or local directory goes to
  another computer. `window.json` keeps these names: what it has without a
  computer is of this one, as before.
  A repository of another computer with a first commit in common with one of
  this computer is shown under it, the one of the same name first: its main
  working tree, whether anything runs there or not, then its worktrees, which
  are tied to it. In the folded list that main working tree has a square as
  small as those of worktrees. A computer whose connection is lost
  keeps its lines as they were, and is tried again only when the link hears
  it on the local network, when the link has a connection to it, when it is
  connected again after it was disconnected, when the link starts again, or
  when the user clicks on something of it. What waits on every computer is in
  one panel. The window tells of the other computers too when no icon does.
  Opened on a session of another computer, as the icon does, it shows that
  session once its computer answers.
- **In the icon.** `gypaete-tray` holds a connection per paired computer in
  the same way: the names, how a computer is reached and what makes it worth
  trying again are in `gypaete-client`, for the window and the icon. It
  starts neither the link nor a daemon. Each computer is reached on a thread
  of its own, so that one that does not answer holds nothing back. A lost
  connection is tried once more at once, then only on what the link says. A
  computer that does not answer is neither counted nor listed; what was
  already told of it is kept, across a restart of the icon too, so that
  nothing is told twice when it is back. The first time a computer answers,
  what was there already is no news. Restarting and stopping are of this
  computer only. The icon keeps the connection between the two links open
  for as long as it runs, where it was open only with a window before.
- **The page "Computers"**
  ([ADR-0062](adr/0062-the-computers-are-kept-on-a-page-of-the-window.md),
  proposed). The indicator under the list is always there, and a click on it
  shows the page in the place of the terminal, as the settings are. What it
  changes it asks of the link on `link.sock`, starting the link when none
  runs: `accept` and `offline` for the three choices Open, Closed and
  Offline, `anywhere`, which it asks with the code of a pairing, or once for
  computers paired before, `disconnect` and `connect` from the menu of a computer, `forget`
  after a question, and a pairing, `pair` or `join`,
  whose request stays open while it runs and is answered by each step, the
  line, the code, the end. The window answers the code on the same
  connection. A link whose build is not the one beside the window is said
  there, with a button that replaces it. A computer that is disconnected,
  or all of them while this one is offline, are not tried, and say so; one
  connected again, or all of them once offline is left, are tried at once.
- **Compression.** `gypaete/link/2` is `gypaete/link/1` with its bytes
  compressed (`squeeze.rs`): a stream of deflate for each direction of each
  client, flushed after all that is written, so that nothing waits. Whoever
  dials offers both names, and the other takes the second if it knows it:
  with a link of a build before, nothing is compressed and all works. The
  client protocol is the same, and nothing is compressed on one computer
  ([ADR-0068](adr/0068-a-session-has-the-size-of-the-window-it-is-used-from.md)).
- **Git.** Another protocol, `gypaete/git/1`, behind the same gate as
  `gypaete/link/1`. It is described
  [below](#main-branches-of-two-computers).
- **Versions.** The version of another computer is that of its daemon, in the
  handshake, cleaned of what a terminal would take for a command. The page
  compares it with that of the window, and `gypaete
  computer list` connects to the daemon of each computer that is connected, for
  3 seconds at most, to ask it. Nothing is refused for a version: the numbers
  only tell the user what to update, and what they promise is in
  [CONTRIBUTING.md](../CONTRIBUTING.md#versions). The build that ADR-0019
  compares is another thing, for one computer only.
- **Not built yet**: without a relay, trying again when the network of this
  computer changes, which ADR-0050 describes; pairing through a relay.

### Main branches of two computers

**Exists today**, tried between two links and two daemons on one computer
([ADR-0053](adr/0053-each-computer-merges-into-its-own-main-branch.md)).

- **What is followed.** The branch the main working tree of a repository has
  checked out, by the one of the same name in the same repository of each
  paired computer. The same repository is one with a first commit in common,
  the one of the same name first, as in the window. Where the two have
  different branches checked out, neither follows the other.
- **How a daemon hears of it.** It follows `watch` on `link.sock`, and waits
  by inotify for the socket when no link runs. For each paired computer that
  can be reached, one thread holds a connection to its daemon through
  `computers/<name>/daemon.sock`. When no daemon runs there, none is started:
  another thread waits for one on that connection, until it answers, the way
  to that computer is lost, or the wait is given up, because the computer was
  disconnected or forgotten, or this one is offline or its daemon stops. When
  a daemon that was followed is lost, the next one is waited for in the same
  way, once. The first thread asks for `ListMains`, once with
  `follow`: from then on that daemon sends `MainsChanged` when one of its
  main branches moved. Both therefore keep a connection while they are
  together, window or not. Nothing asks from time to time: over 20 seconds
  with nothing to do, neither of two connected daemons ran at all. What git
  does in a main working tree by itself, a commit typed there for example, is
  noticed the next time worktrees are listed.
- **The fetch.** The daemon runs `git fetch` for that one branch, into
  `refs/gypaete/<computer>/<branch>`. The address is
  `gypaete::<computer>/<repository>`, which git gives to the helper
  `git-remote-gypaete`: a link to the `gypaete` program, in `git/` of the
  runtime directory, on the `PATH` of that fetch only. The helper asks
  `link.sock` for `git` and carries the bytes.
- **What is served.** The link of the other computer asks its daemon for the
  repositories it knows, refuses when none runs, and runs `git upload-pack`
  in the one of that name: a name, never a path. It shows the branch the main working tree has checked
  out and no other, in the version of the protocol that gives only what is
  shown. There is no way to push: the link runs nothing else, and the helper
  refuses.
- **Forward.** When the main branch here has nothing the other lacks, it is
  brought forward by `git merge --ff-only`, and the worktrees it made late
  are asked to take it in, as after a merge. When git refuses, for a file
  that is not committed and in the way, the line of the main working tree
  says why, with "Bring forward" to try again.
- **A new worktree** made from the main branch waits for the other computers
  that are followed to be asked, for 2 seconds at most, and not for one whose
  daemon is stopped.
- **Parted.** When each has commits the other lacks, `WorktreeInfo.mains`
  says how many, and the line of the main working tree says it on both
  computers. `JoinMain` merges the other into this one, with a merge commit:
  - with a `.gypaete/check`, apart, as worktrees merged together are
    ([ADR-0044](adr/0044-worktrees-are-merged-together-once-tested-together.md)):
    the main branch goes forward once the tests passed;
  - without, at once, and it is said that no test ran;
  - when they conflict, Claude Code is started in a worktree
    `join-<computer>`, asked to merge, and to say that it is ready: it is
    then merged as any worktree.
  The other computer follows by a fast-forward.
- **Limits.** A computer that is closed or disconnected lets nobody fetch
  from it. A main branch that is moved back by hand is brought forward again
  by the other one. A computer with a Gypaete that does not know `ListMains`
  is not followed, which only the log of the daemon says. What was fetched
  from a computer that is forgotten stays under `refs/gypaete/`, and is not
  used.

## Sessions and survival

A session is one agent (or plain shell) running in a pseudo-terminal, with a
status, attached to a worktree. **Today** a session is a program in a
pseudo-terminal, with a status when the program is an agent Gypaete knows,
and with the repository and the worktree it was started in when the daemon
knows that repository. Its host keeps both, so they survive the daemon.

| Event | Effect on a running agent | |
|---|---|---|
| The desktop window is closed, or the UI crashes | None. The daemon keeps tracking the session. | Exists today |
| A client loses its connection (phone goes offline) | None. On reconnection the client gets the current screen, then live updates. | Exists today, for local clients |
| The daemon crashes or is upgraded | None. Hosts keep the agents alive; the new daemon finds the hosts and asks each one for its screen. | Exists today |
| A host process crashes | That session's process is lost, and what its terminal showed with it. Other sessions are unaffected. The session stays in the list, stopped, and is started again as after a reboot. | Exists today |
| The machine reboots, or everything was stopped | Processes are gone. The sessions are still listed, stopped, and each one is started again when it is asked for: an agent with its own resume (`claude --resume`), in a terminal that shows what it showed. | Exists today, tried with stand-ins for the reboot and for the agent |

The last row is a deliberate limit. Gypaete does not try to checkpoint
processes. It keeps enough (the command, the working directory, the agent
and the agent's own session identifier, what the terminal showed) to start
the session again where the agent's native resume allows it.

**Stopped sessions, exist today**
([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)).
The daemon keeps a record of each session from the moment it
knows it, in the data directory (see
[Files that outlast a daemon](#files-that-outlast-a-daemon)). A session
that has a record and no host is *stopped*: it is listed with the others,
nothing runs in it, and there is nothing to attach to.

- A session becomes stopped when its host ends without having been asked to
  close it: when everything is stopped, when the host is told to terminate,
  when it is lost. Closing a session is what forgets it, running or
  stopped.
- Nothing starts a stopped session but a client that asks for it: a click
  on its line in the window, Enter where its terminal would be, or `gypaete
  attach`. It keeps its identifier, its name and the date it was created.
- What starts depends on what the session was. An agent goes on with its
  conversation (see [Status from hooks](#status-from-hooks)). The shell of
  the user is a new shell, in the same directory. Any other program would
  do again whatever it did, so it waits: a line in the terminal of the
  session says which command it is, and Enter runs it. The worktree of the
  session is neither created nor set up again.
- The terminal shows what it showed. A host that ends on request writes the
  history and the screen of its terminal, with their colours, and the next
  host of the session starts from them: the program writes below. Only the
  main screen is kept: what a full-screen program drew on the alternate
  one is not, nor the modes it had set.
- A worktree is not removed under a stopped session, which would start
  there again: the session is closed first, or with it by a client whose
  user agreed to that.

A session whose program ended stays in the list, with its last screen and its
exit status, until it is closed. The shell of the user is an exception: when
it is left, by `exit` or by the end of its input, the daemon closes its
session, and clients only hear that it is gone. Claude Code and Codex are
the other one, when they end with the exit code 0 and were not asked to
print an answer and end. A shell or an agent that a signal ended was not
left: its session stays, and so does that of an agent that failed, and that
of one that never ran because its worktree could not be set up, for what was
said to be read. A session can be watched by several clients
at once; they share one size, which is that of the client the user acts in
([ADR-0068](adr/0068-a-session-has-the-size-of-the-window-it-is-used-from.md)).
The client library knows whose size it is (`sizing.rs`) from what it asked for
and from what the host says each time the size changes: while it is that of
another client, `RemoteTerminal::resize` only notes the room there is, and
`RemoteTerminal::take` asks for it, when the user opens the tab, comes back to
the window, clicks, types or pastes. The window draws such a session whole
until then, in smaller characters if it has less room. Each client has its own
place in the history: one that scrolls back does not move the others, and what a
client types brings its own view back to the bottom, and no other
([ADR-0021](adr/0021-each-client-has-its-own-place-in-the-history.md)).

While no daemon runs, the hosts keep their programs running and nothing is
lost, but nobody can reach them. A client that needs a daemon starts one: the
command-line client when it is next used, the desktop application as soon as
it loses its connection. If that fails, the desktop application says why and
tries again when asked to, not on a timer.

## Agent integration

### Pseudo-terminal first

Agents run as their vendors' own CLIs inside a pseudo-terminal, exactly as they
would in any terminal emulator.
([ADR-0003](adr/0003-pty-first-agent-integration-with-hook-based-status.md))

This keeps every feature of every agent's interface, works with anything that
runs in a terminal, and keeps authentication the vendor's business:
subscriptions and API keys both work because Gypaete never talks to a model
provider itself. A plain terminal session, with no agent, is the same mechanism
with a shell as the program.

The cost is that Gypaete does not understand the conversation. It sees
characters, not messages, tool calls or permission requests. That is what the
next section is about: an additional mode, not a replacement. One through a
protocol shared by several agents, such as ACP, is planned after v1.

### Conversations

**Exists today, for Claude Code, on trial, and the default of the window**
([ADR-0072](adr/0072-an-agent-can-be-a-conversation-that-gypaete-draws.md)). A
session can run its agent without its terminal: `CreateSession.conversation`,
and `SessionInfo.conversation` in what is listed.

```mermaid
flowchart LR
    A["claude --print<br/>lines of JSON"] <--> H["Host<br/>Conversation, Thread"]
    H <--> D[Daemon]
    D <--> C["Client core<br/>entries, blocks"]
    C --> W["Window<br/>the page"]
```

- **The adapter** (`claude/stream.rs`, `conversation.rs` in `gypaete-agents`) is
  the only code that knows the lines of Claude Code. Those that answer a
  permission or interrupt are not documented: a line of a kind it does not know
  is passed over and its kind logged, and what was observed is kept as tests.
- **The entries** (`conversation.proto`) name no agent: what the user said, what
  the agent said, a step with what it gave, the end of a turn, a notice. Beside
  them is the state: what is asked, what waits to be read, what runs in the
  background, the model, the effort, the mode. What an agent can do is told
  apart (`ConversationAbilities`), when it changes.
- **The mode it starts in** is that of its terminal. Without one, Claude Code
  asks first where its terminal starts in `auto`. The adapter reads the settings
  it goes by, and asks for `auto` when neither they nor its arguments name a
  mode. Where that is refused, it stays as it is.
- **A clear** empties the thread and its file. The clients are sent all there is,
  as of another run.
- **The host keeps them** (`thread.rs`), 20,000 at most, and adds them to a file
  as they come, so that they are there after a host that was killed. What a step gave goes with it up to 2 KiB; the rest is kept up to 256
  KiB, and asked for apart.
- **A client pulls**, as it does for a screen
  ([ADR-0015](adr/0015-clients-pull-grid-updates.md)). `Next` has the number of
  the last state it has, and is answered once there is another: the entries that
  are new or changed, and for a text that is being written, only what was added.
  The last 60 come first, older ones on request. The window takes what is new
  from another computer every 200 ms at most ([what it costs](performance.md#an-agent-without-its-terminal)).
- **What the user does is a whole request**: `Say`, with an identifier its client
  chose so that none is taken twice, take back, answer, interrupt, change the
  model, the effort or the mode, stop a task. Who answers first wins.
- **What is allowed is what is read.** A request has all that the agent gives to
  what it uses, known to the adapter or not. It is cut as an entry is, with how
  many lines are missing (`AskedStep.left`), and `ReadAsked` gives all of it.
- **What Gypaete tells an agent** is said in the conversation, where it would be
  typed in a terminal. The status, the title and the identifier of the
  conversation still come from the [hooks](#status-from-hooks).
- **Who it says it is.** Claude Code names by itself how it is run
  (`CLAUDE_CODE_ENTRYPOINT`, which 2.1.358 sets to `sdk-cli` there, whatever it
  is given). Gypaete neither sets nor changes it, and reads no login.
- **Trust.** Claude Code does not ask whether a folder is trusted when it has no
  terminal, and runs the hooks of its project. The daemon refuses to start one
  there with `NotTrusted` until a client says that the user agreed, once for a
  repository and its worktrees.
- **From one to the other**, `SwitchSession` stops the program and starts it on
  the other side with `--resume`. It is refused while the agent is at work. What
  was said in the terminal is not read from the files of Claude Code: a notice
  says that it is missing. The identifier of a conversation is only kept once
  something was said in it: Claude Code refuses to take up one that is empty,
  but for one that `/clear` began, which it keeps.

What lays the entries out as blocks, with the steps of a turn in one line, is in
`gypaete-client`, for the window and the phone, and so are the words it is told
in (`words.rs`). The phone is given the blocks that changed since it last drew,
five times a second at most (`gypaete-phone`, `talk.rs`). It allows something
once, never from then on, and refuses to while a part of it was not read there.

### Status from hooks

Following progress needs to know, for each session, whether its agent is
**idle** (there, and nothing was asked of it yet), **working**, **waiting**
(for a permission or an answer) or **done** (turn finished, waiting for the
next request), besides **exited**. Parsing the screen to guess them is
fragile. Instead, Gypaete uses the hook systems the agents already provide:
commands the agent runs at defined points of its life cycle.

**Exists today, for Claude Code and Codex**
([ADR-0017](adr/0017-agent-status-from-hooks-given-at-launch.md) and
[ADR-0027](adr/0027-codex-is-given-its-hooks-and-their-trust-at-launch.md)).
What follows is said of Claude Code; what differs for Codex
comes after:

```mermaid
sequenceDiagram
    participant A as Agent (claude)
    participant K as gypaete hook
    participant D as Daemon
    participant H as Session host
    participant C as Clients
    A->>K: runs its hook, with a JSON object
    K->>D: an event, for session $GYPAETE_SESSION
    D->>H: the event
    D-->>K: ok
    K-->>A: ends, having printed nothing
    H->>D: the session, with its new status
    D->>C: the session changed
```

- **Starting the agent.** A session whose program is named like an agent
  Gypaete knows is started as that agent; `gypaete new --agent` names the
  agent of a program called something else, or `none` to start a plain
  program. For Claude Code, the daemon writes settings that hold the hooks
  in the directory of the session and adds `--settings <that file>` to the
  command. Claude Code adds such hooks to the user's own, so no file of the
  user is touched. A `--settings` the user gave is merged into the file. The
  session is described by the command that was asked for.
- **Reporting.** Each hook runs `gypaete hook claude`, which turns what
  Claude Code says into one of seven events (started, turn started, active,
  blocked, unblocked, turn ended, ended) and sends it to the daemon. It
  always succeeds, and prints nothing, so that it does not change what the
  agent does; without a daemon it gives up at once. There are two exceptions.
  The hook that starts a conversation answers with a few sentences for the
  agent: in a worktree, on how to say that its work there is ready to be
  merged (see [Worktrees](#worktrees)), and for Claude Code, on how to mark a
  command that does not end by itself. Where there are topics, it says how to
  keep them, and to the agent of the main working tree that it writes down what
  its user wants and commits the files of the topics alone. The hook that starts a turn of Claude
  Code says that it takes a note, and the daemon may answer it with one: what
  the agent is to be told without a turn of its own, as that a proposal of it
  was dismissed (see "What is off topic" in [Worktrees](#worktrees)). It is printed
  as context of what the agent is asked.
- **Taking a conversation up again.** What Claude Code reports carries the
  identifier of its conversation, which the daemon keeps with the session.
  A session that is started again is given the options it was first started
  with, those that say how the agent works, then `--resume` and that
  identifier: not its first request, which would be made a second time, nor
  what chose a conversation. An option the adapter does not know is left
  out, with its value. Without an identifier, an agent that was started
  with arguments waits to be asked for, as any other program does.
- **Keeping the status.** The host of the session keeps it, with the terminal
  state: it survives the daemon. The session is waiting as long as one wait
  is not over, whatever else happens, and otherwise it is what the last turn
  event said. Sub-agents wait under a key of their own, so that what one of
  them does never hides that another waits.
- **Tasks in the background**
  ([ADR-0039](adr/0039-tasks-in-the-background-keep-an-agent-at-work.md)). The
  end of a turn of Claude Code says how many commands, sub-agents, monitors
  and workflows still run. With any, the session stays *working*, with what
  they are, and whatever waits for the agent to be done waits for them too. A
  command whose description starts with `Server:` is left out, and so is the
  watch that Claude Code starts by itself on a published artifact. Codex does
  not tell what it left running, and is *done* at the end of its turn.
- **The model.** Most hooks of Claude Code give the model by its full name,
  such as `claude-opus-5-5`: all of them but those of a request and of the
  end. The host keeps the last one the agent itself gave, not one of its
  sub-agents, and the session carries it. `/model` runs no hook, so the
  model it chose is told by the next tool call or end of turn. Codex gives it
  to every hook. The tab that is shown writes it after its name.
- **What it is doing** ("Edits view.rs"), for Claude Code only
  ([ADR-0067](adr/0067-an-agent-tells-what-it-is-doing-in-words-that-hold-nothing-of-it.md)).
  The hook that runs before a tool makes a few words of it in its own process:
  the kind of the tool, and at most the name of a file, or a program and a task
  of a closed list in our code: nothing is copied from a command. They go to the daemon, which keeps the last ones of each session in
  memory until its turn ends, and gives them to no host, file or log. A client
  asks for the next ones with `NextActivity`, and is answered when there are
  some. The window asks after it has drawn a page of a project where an agent
  works, so nothing is sent while no such page is seen.
- **Showing it.** `gypaete list` shows the status and a few words that came
  with it: what is waited for, or the first line of what the agent last
  said. In the desktop application the tab of a session has a mark in the
  colour of its status, and the line of a working tree says the most
  pressing of what its tabs say, with those few words: an agent that waits
  comes before one that is done, and that one before one at work. The
  icon of the notification area sends a system notification when a session
  starts waiting, finishes a turn, asks something or proposes a session, unless
  the user has it in front of them, and takes it back once it is out of date; a
  click on it leads to the session. Without that icon, the desktop
  application sends them, and takes none back.

What it relies on was observed with Claude Code 2.1.347, and is listed in the
ADR with its limits: the main one is that a session still shows *waiting*
between the moment a permission is accepted and the end of the tool that
needed it, because Claude Code reports nothing in between.

**Codex** goes through the same steps, with an adapter of its own:

- Its hooks are given as `-c hooks.<Event>=…` options, and nothing is
  written. Codex only runs hooks that were trusted: Gypaete gives it, in the
  same way, the digests of its own hooks and of no other. The hooks of the
  user and of a project are still reviewed in Codex.
- A conversation is taken up again with `codex resume` and its identifier.
- Codex says nothing before its first request: until then its session shows
  no status, and not *idle*.
- A turn that ends because the model did not answer is told by the hook of
  the request to the model, and shows the reason.

It was observed with Codex 0.177.4, and tried in a session of Gypaete, both
against a local stand-in for the model of OpenAI: not with an account, nor
for real work.

Planned, for the other agents:

| Agent | Mechanism | Notes |
|---|---|---|
| OpenCode | A JavaScript/TypeScript plugin module | Not a shell hook; needs its own small adapter |
| Gemini CLI | To be verified | No official documentation was checked yet |

Where an agent can only be given hooks through its configuration files, that
must be visible, scoped and reversible: Gypaete shows what it writes, limits
it to the sessions it launches where the agent allows, and can remove it.

Signals that do not depend on any agent are planned as a fallback and for
plain shells: the terminal bell, desktop-notification escape sequences, title
changes, and the exit of the child process.

Each agent is described by an adapter in `gypaete-agents`: how to start it so
that it reports, what its reports mean, and how to start it again in the
conversation it was in. Codex was the test of that boundary: it needed one
module there, and nothing changed in the daemon, the host, the protocol or
the clients.

### What an agent is told

**Exists today, for Claude Code**
([ADR-0032](adr/0032-the-changes-of-a-worktree-are-read-in-its-place.md)).
`TellAgent` has two parts: what the user asks for, on one line,
and what goes with it. The daemon refuses unless the status of the agent is
*idle* or *done*, or *working* with nothing but tasks in the background, and
keeps nothing for later; a message has 256 KiB at most.
The adapter says what to write in the terminal. For Claude Code, the line is
typed, the rest is a bracketed paste without control characters, and Enter
ends it, all in one write. A line that is more than plain words is pasted as
well, for it not to be read as a command.

With Claude Code 2.1.347, on a throwaway repository, a message of 161
comments and 34 KB, with accents, blank lines and blocks of code, was found
whole in its conversation, and it started on it. Tabs become four spaces
there. `ListAgents` tells which agents can be told something.

### What is used of the subscription

**Exists today, for Claude Code**
([ADR-0048](adr/0048-the-limits-of-an-account-come-from-the-status-line-of-its-agent.md)).
Claude Code gives the limits of the account to its status line only
(`rate_limits.five_hour` and `seven_day`: the share used and when it starts
again), once the session had an answer. The settings it is given at launch
hold a status line, `gypaete status-line claude`, which reports them to the
daemon (`ReportUsage`, one exchange, as a hook) and then runs, by `sh`, the
status line the user had: from their `--settings`, from the project
(`.claude/settings.local.json`, `.claude/settings.json`) or from their own
settings, looked for at launch.

The daemon keeps, for each agent, the last thing said of each window, in
memory, and tells the clients that subscribed (`UsageChanged`); `ListUsage`
answers what is known. A report carries a mark, for Claude Code the time it
waited for its model: a session that says again what it said, as one at rest
does, is not news. The window shows one gauge for each agent under the
terminal, filled with the share used of the limit closest to its end; nothing is asked on a
timer, and the window draws again only when the time of a limit comes. With
Claude Code 2.1.347, a real session reported its limits to a daemon of its
own on 2026-12-25.

### The agents that are offered

**Exists today**
([ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md)).
`gypaete-agents` also holds the list of the agents that Gypaete
can start by their name: Claude Code (`claude`), Codex (`codex`), OpenCode
(`opencode`) and Mistral Vibe (`vibe`). Being in that list is not having an
adapter: only Claude Code and Codex report their status and take their
conversation up again. The two others are started as any program is, and the
window says "status not shown" beside them. Neither was started in a session
of Gypaete: each only answered `--version` on the machine of the owner, on
2026-12-23.

- **Installed** is said of an agent whose program is an executable file in
  one of the directories of the `PATH` the client gives, the absolute ones
  only. The daemon looks when it is asked, and at no other time. Only the
  name of the file is looked at: nothing is run.
- **Offered and preferred** are what the user chose, kept by the daemon in
  `agents.json`. Until a choice is made, every agent that is installed is
  offered, and the first of them is preferred.
- **In the window**, "Settings" under the list shows them where the terminal
  is, each on a line of the same shape as the settings of the window: a click
  on it offers the agent or no longer does, and a click on "prefer" makes it
  the one the `+` of a repository starts. Escape closes it. The `+` above the tabs offers a terminal, then each agent
  that is offered below a line; with no agent offered it opens a terminal at once.
- The command line has nothing for the agents yet: they are chosen in the
  window.

## Terminal

**Exists today:** `gypaete-term`, a UI-agnostic crate that spawns a program in
a pseudo-terminal with `portable-pty` and maintains the terminal's state (grid
of cells, cursor, scrollback) with `alacritty_terminal`.
([ADR-0005](adr/0005-alacritty-terminal-and-portable-pty.md))

How it is organized:

- A `Terminal` owns the program, the pseudo-terminal and the emulator. Three
  threads serve it: one reads the program's output and feeds the emulator, one
  writes input, one ends a screen update that the program started and never
  finished. None of them polls: each blocks until it has something to do.
- The owner is told what happened through **events** (the screen changed, the
  title changed, the program exited), delivered to a callback.
- The owner reads the screen as a **snapshot**: a flat array of cells with
  their colors already resolved, the cursor, and the input modes the program
  asked for. A snapshot is refilled in place, so drawing frame after frame
  allocates nothing once warmed up. It is also the natural thing to send to a
  client that is not in the same process.
- Keys, pasted text and mouse events are turned into bytes by pure functions,
  given the input modes of the snapshot. The same functions decide where the
  wheel goes: to the program if it asked for the mouse, as cursor keys to a
  full-screen program that did not, to the terminal's own history otherwise.
  A program that asked is told the same way when its terminal gains and
  loses the focus. In the desktop application that is when the keys typed
  in the window start and stop being for that terminal: another session is
  shown, a prompt of the window is open, or another window of the desktop
  is typed in. A window that opens on a session whose program listens tells
  it once that it has the focus.
- The emulator numbers its lines, and a snapshot says which ones it shows.
  The numbers start over when lines cannot be followed any more: another
  size, a history that was cleared, the alternate screen.
- What a user selected is a `Selection`: two positions in those lines, what
  it is made of, cells, words or lines, and the text it is of. Pure
  functions give the cells it covers on a snapshot, the lines to read
  because no snapshot showed them, and the text to copy, with a line that
  the screen cut as one line. It is over when a snapshot, or a line that was
  read, has another text there. Every client selects by these rules, and
  none needs the emulator for it
  ([ADR-0020](adr/0020-text-is-selected-by-each-client.md),
  [ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md)).

**Exists today:** the session host is what runs a `Terminal`. When the screen
changed and a client is waiting for a frame, the host takes a snapshot and
sends the rows that differ from the last frame that client got. It keeps,
for each client, how far back into the history that client looks, and takes
one snapshot for each place that is looked at: one, when nobody is scrolled
back. A view that is scrolled back stays on the same lines while the program
writes, until the history forgets them
([ADR-0021](adr/0021-each-client-has-its-own-place-in-the-history.md)). It
also keeps the colors each client draws with, and resolves those of its
frames with them
([ADR-0026](adr/0026-each-client-says-the-colors-of-its-terminals.md)). The client
library applies frames to a snapshot of its own, which the desktop
application draws with GPUI and `gypaete attach` redraws in the terminal it
runs in. The same pure functions encode the input on the client side.

The desktop application asks for a session at the first layout of its view,
when the size of the grid is known, so that the program never draws for a
size that was only a guess.

The crate has no UI dependency on purpose. The terminal state lives on the
daemon's side of the protocol, in the host, so that:

- a client that connects or reconnects, including a phone, gets the exact
  current screen instead of a blank terminal;
- several clients can watch the same session;
- the fallback status signals can be observed without any client attached.

Both third-party crates are wrapped: the rest of the code base sees
`gypaete-term`'s own types. If one of them has to be replaced, only this crate
changes.

## Worktrees

A git worktree is an additional working directory attached to the same
repository, checked out on its own branch, sharing the object store. Creating
one takes about as long as a checkout and no extra clone, and it lets several
agents change code at once without touching each other's files.

The model ([ADR-0010](adr/0010-worktree-model.md)): **one task = one worktree =
one branch.** A working tree has tabs, and as many of them as wanted are agents
or terminals ([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md),
which replaces the one main agent of ADR-0010).

A worktree isolates tracked files and nothing else. The design has to account
for what it leaves shared or missing:

- **Untracked and ignored files are not there.** A fresh worktree has no
  `.env`, no installed dependencies, no build output. Each repository therefore
  declares a setup script that Gypaete runs after creating a worktree.
- **Ports, databases, containers and global caches stay shared.** Two agents
  that both start the development server on the same port collide. v1 does not
  solve this; the setup script can assign distinct ports.
- **A branch can be checked out in only one worktree at a time.**
- **Build output is per worktree.** For Rust projects that means one `target/`
  directory each: more disk, and a cold build in every new worktree. Sharing a
  target directory or a compiler cache is left to the setup script.

On NixOS the environment question has a clean answer: a flake development shell
loaded by direnv in each worktree gives every agent the same pinned toolchain
without installing anything globally.
**Exists today**: what a session runs is given the environment of its
directory before it starts, where there is an `.envrc` and direnv is
installed, and an `.envrc` that is allowed in the main working tree is
allowed in its worktrees while it is the same
([ADR-0030](adr/0030-a-session-is-given-the-environment-of-its-project.md)).
A shell loads it by itself, with the hook of its user. Claude Code follows it
while it runs: when the `.envrc`, the flake or another file `direnv` looked at
changes, `gypaete keep-environment`, run by a hook, loads it again, and the
next command of the agent has it and is told. When it cannot be loaded, the
one before is kept and the reason is told.

There is no container or VM isolation in v1.

**Exists today**
([ADR-0018](adr/0018-git-is-the-record-of-worktrees.md)), from the
command line, and from the window for what is said at the end:

- **Repositories.** `gypaete repo add` makes the repository of a directory
  known to the daemon, under a name. Without a name it is called after its
  directory, as near as a name can be: `.nixos-config` gives `nixos-config`,
  and a second repository of that name `nixos-config-2`. Nothing is scanned
  for, and `gypaete repo remove` forgets one without deleting anything. That
  list is all the daemon stores.
- **Git is the record of the worktrees.** The daemon asks git each time, so a
  worktree made by hand with `git worktree add` is one like the others, and
  one removed by hand is gone. A worktree is called by the name of its
  directory.
- **A task.** `gypaete new --worktree <branch> -- <program>` starts the
  program in the worktree of that branch. A branch that is checked out
  somewhere is joined there, which is how more terminals are opened on a
  task. Otherwise the worktree is created in
  `<data directory>/worktrees/<repository>/<branch>`, with `/` and whatever
  else a directory should not be called replaced by `-`, and the branch with
  it if it does not exist, from `--base` or from what the main working tree
  has checked out.
- **A worktree that nobody named.** A client can ask for a session in a new
  worktree without a branch
  ([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md)).
  The daemon then makes a new branch and a new worktree, and calls both by
  a word from a list of its own: `avens`, `tarn`, `chamois`. It takes the
  first one, from a place in the list that the clock chooses, that is
  neither a branch of the repository, nor one of its worktrees, nor a
  directory where its worktrees are made, and tries the words again with a
  number when all are taken. `ProposeWorktree` answers with such a name and
  makes nothing: the window shows it to the user, who agrees to it or types
  another. The name is not kept for whoever asked. The command line always
  names the branch.
- **What is left in a worktree.** With each worktree, a listing tells what
  nobody had to say: how many of its commits the main working tree does not
  have, how many files are not committed, when something last changed, and which
  programs have their folder there (`WorktreeInfo.remains`). A worktree that was
  just made and one whose work is merged have the same commit. The log of its
  own `HEAD` tells them apart: whether a commit was made there. Where none was,
  nothing is told, and so it is once git forgot that log, after 90 days as it
  is set by default. The programs are read from `/proc`, with the session each
  was started in, if any. Nothing is watched: this is read at a listing, and
  again when a worktree is removed as finished. `RemoveWorktree` then names the
  commit the user agreed to, and is refused if the worktree has another one,
  holds something that is not merged, changed in the last 15 minutes, or has a
  program in it that is of none of the sessions that are closed with it.
- **A repository that was moved.** The daemon knows a repository by its
  path. When nothing is there any more, it is listed as missing.
  `RelocateRepository` gives it the path where it is now, which must be that
  of a repository and of no other the daemon knows; nothing checks that it
  is the same one. It keeps its name. Git is asked to repair its worktrees
  (`git worktree repair`), those that were inside its directory and moved
  with it included, and the sessions that were stopped in that directory
  start again in the new one. Only the window asks for it today.
- **The order of the repositories** is that of `repositories.json`: they are
  listed in it, and so are their worktrees. One that is added goes last, and
  `MoveRepository` gives it another place
  ([ADR-0037](adr/0037-the-daemon-keeps-the-order-of-the-repositories.md)).
  Only the window asks for it today.
- **The order of the worktrees** of a repository is kept there too, by their
  names; which there are is still asked of git. The main working tree is the
  first. One that has no place yet goes last and is given it, when Gypaete
  makes it or when it is first listed, and one that is gone leaves nothing.
  `MoveWorktree` gives one another place
  ([ADR-0041](adr/0041-the-daemon-keeps-the-order-of-the-worktrees.md)).
  Only the window asks for it today.
- **Another name for a branch.** `RenameBranch` renames the branch that a
  worktree has checked out, with `git branch --move`. The directory of the
  worktree, and the name the daemon calls it by, stay as they were: programs
  run there. The main working tree is refused, and so are a worktree on no
  branch and a name that cannot be one. Only the window asks for it today.
- **The setup script** is the executable file `.gypaete/setup` of the main
  working tree. It runs once, in a worktree that was just created, in the
  terminal of the session that asked for it and before its program:
  the daemon starts `gypaete after-setup`, which runs the script and then
  becomes the program. What it prints is on the screen. When it fails, the
  program is not started, and the session ends with the script's exit code.
  Ctrl+C interrupts the script, not what waits for it: a script that ends on
  it has failed, and one that cleans up and succeeds is followed by the
  program.
- **The teardown script** is the executable file `.gypaete/teardown` of the
  main working tree. It runs once a worktree was removed by Gypaete, in the
  main working tree, with `GYPAETE_WORKTREE` set to where the worktree was:
  it clears what the repository keeps for it elsewhere, which git knows
  nothing of. Nobody waits for it, and it has no terminal: that it failed is
  in the log of the daemon. That of this repository deletes the directory
  the worktree was built in.
- **Where a session is.** `gypaete list` shows the repository and the
  worktree of each session, and `gypaete worktree list` the sessions of each
  worktree. A session that was started with a plain directory is placed by
  asking git once.
- **Removal.** `gypaete worktree remove` refuses the main working tree, a
  worktree in which a session still runs, and one for which a session is
  being started. Git refuses one that holds modified or untracked files,
  unless `--force` is given. The branch stays, unless the client asked for it
  to go too: `git branch --delete` then deletes it last, and refuses one that
  is not merged. Ignored files do not count as
  work for git: they go with the worktree. A client can name sessions to
  close with the worktree, those its user was told of: they no longer
  prevent the removal, and any other still does. The daemon first looks for
  what git would refuse, a worktree that is locked or that holds work, so
  that nobody loses a session for a worktree that stays; it then closes
  them, waits until they are gone, and asks git. The window does this; the
  command line closes nothing.
- **What is not merged.** `CompareWorktree` counts the commits of a worktree
  that what the main working tree has checked out does not have
  (`git rev-list --count`), and names both branches. Only the window asks for
  it today, before a removal.
- **What changed**
  ([ADR-0032](adr/0032-the-changes-of-a-worktree-are-read-in-its-place.md)).
  `ListChanges` compares a worktree with the common ancestor it
  has with what the main working tree has checked out, and tells the files,
  what became of each and how many lines came and went; then the same for
  what is not committed, with the files git does not follow and does not
  ignore. `ReadChange` tells the lines of one of these files, with three
  lines around each change: 2000 lines or 256 KiB at a time. Git is ended
  once enough was read of what it prints. At most 3000 files are told, and how many
  more there are; a line is cut after 2000 bytes; an untracked file of more
  than 32 MiB is told as large, without its lines. Only the window asks for
  it.
- **What is left is committed**
  ([ADR-0060](adr/0060-what-is-not-committed-is-committed-from-the-changes.md)).
  `CommitChanges` names the paths `ListChanges` told of as not committed,
  the commit they were told from, and a message. The daemon refuses while a
  session of that working tree has an agent that is not at rest, by the
  sessions it knows when the request comes, and when another commit is
  checked out. It then runs `git add` on those of the paths that are on the
  disk and `git commit --only` on all of them, with the paths on the input
  and taken literally, and the message as it is: what else the index holds
  stays out. Hooks and signing are those of the user, with no terminal.
  Clients are told that worktrees changed. Only the window asks for it.
- **What the remotes have**
  ([ADR-0035](adr/0035-the-daemon-talks-to-remotes.md)).
  Each worktree is listed with how many commits its branch and the one of the
  same name on its remote have that the other does not, as git remembers it.
  `PushBranch` pushes that branch, never by force. `PullBranch` brings the
  worktree forward to what was fetched, or refuses, as for a file in the way
  that git does not keep, even one it ignores. `FetchRemotes` runs
  `git fetch --all`, for one repository or for all of them, one at a time and
  two minutes at most; it can leave out those that were asked lately, and
  then asks for no password. When each was asked, and why it did not answer, is
  only kept in memory.
- **What is ready to be merged**
  ([ADR-0028](adr/0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)).
  `gypaete ready "<what was done>"`, typed in a worktree by its
  agent or by the user, says so; `--undo` takes it back. The daemon refuses
  when something is not committed, when there is nothing to merge, and when
  the main working tree has commits that the worktree does not have: the
  message says what to do. It keeps the commit that was declared, in
  `ready.json`, and asks git at each listing what has become of it. Another
  commit, or a change, and nothing is said any more; the main working tree
  moves on, and the worktree is listed as behind, by how many commits; it
  has everything, and the worktree is listed as merged. One that is behind
  stays ready when what the main working tree got goes with it, by `git
  merge-tree`, and the repository has `.gypaete/check`
  ([ADR-0057](adr/0057-a-ready-worktree-stays-ready-when-main-moves-on-without-a-conflict.md)):
  it is then merged once the two are tested together. `gypaete worktree list`
  has a column for it when there is something to say. An agent is told
  of the command, by the full path of the program, when its conversation
  starts in a worktree. In one try on a throwaway repository, Claude Code was
  asked to close its worktree: it took in the commit that the main working
  tree had made meanwhile, and said that it was ready. Codex is answered the
  same, which was not tried.
- **The merge**
  ([ADR-0029](adr/0029-the-window-merges-a-worktree-that-was-read.md)).
  `MergeWorktree` brings the branch of the main working tree
  forward to the commit that is ready, with `git merge --ff-only`, and then
  removes the worktree with the sessions its user was told of. Everything
  that would prevent it is looked for first: the worktree is ready at the
  commit the user agreed to, no agent works or waits there, and nothing
  prevents the removal. Nothing is pushed. A file of the main working tree
  that git does not keep, even one it ignores, is never replaced: the merge is
  refused, and names it. Only the window asks for it. A worktree that is
  ready but behind is not brought forward to: the window has it merged as
  one worktree merged together, below.
- **The review by an agent that did not write it**
  ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)),
  its first step, the review of resolutions and that of repairs. `gypaete ready` said from Claude Code in a worktree of a
  repository whose review is on, as it is by default, starts a reviewer:
  Claude Code, in a tab "Reviewer" of that worktree, with Opus at effort
  `high`, `--permission-mode dontAsk`, its tools that write denied, and only
  the commands that read allowed (git, search, the usual test runners by
  name) with `gypaete reviewed`. Its first request, built by
  `gypaete-agents/src/review.rs`, holds what the user typed in the sessions
  of the author (`asked.json`, above), the questions the author asked and
  their answers, what the author said with `gypaete ready`, the messages of
  its commits, the command that shows the change, and `.gypaete/review` read
  from the main working tree, or as it is kept on this computer when there is none; not the conversation of the author. The
  reviewer ends with `gypaete reviewed`, its verdict on the standard input
  in the form `gypaete reviewed --help` gives. The daemon checks with git
  that the worktree is at the commit it read with nothing changed, or the
  review counts for nothing, and keeps it in `ready.json`. Blocking points
  are typed to the author once it is at rest, three reviews at most: the
  author corrects them or answers with `gypaete ready "<line>" --answer
  <number> "<why not>"`, which starts the next review. A point the author
  contested and the reviewer keeps ends the review at once, for the user. An
  author that ends its turn without saying it is ready again ends it too.
  When all that an author did since the last review is to take the main
  branch in, and git finds files it resolved by hand (`git show
  --remerge-diff`), the next review is of that resolution alone. It counts
  apart from the three, goes back to the author once, who corrects it in the
  merge commit itself, and what it finds is added to the verdict on the
  change (`Resolution` in `reviews.rs`). A set that goes by itself, below,
  waits for it: a worktree whose resolution has a blocking point left, or
  was not reviewed, stops there and its line says why. What an agent
  repaired in the folder of a merge together is reviewed too, once the check
  passes and before the user is asked (`review_the_repair` in
  `registry/together.rs`): the reviewer is told what was put together, and
  its verdict is kept with the merge, in `together.json`. Its blocking
  points go back to the agent that repairs, three reviews at most; without
  it, they are for the user. The page of the merge says what it found, asks
  the user to read the repair first only when it did not come out clear, and
  has "Merge without waiting" meanwhile. `dry_run.rs` is the dry run of
  merges without the user: nothing is merged by it. When the user merges a
  worktree, alone or with others, it looks at the files git says it changes
  and at its review, and notes in `dry-run.jsonl` whether the rule that is
  tried would have let it go: all in `docs/` but `docs/adr/`, or nothing but
  lines added to files of tests, known by their names, and a review that
  found nothing that blocks. `MergedTogether.would_go` names those, for the
  notification of a merge together.
  `registry/reviews.rs` holds what is under way, and keeps it on a thread of
  its own; `reviews.rs` decides the next round and numbers the points. The
  reviewer is not the agent of its worktree: it cannot say `gypaete ready`,
  is told no update nor repair, is handed nothing, and is closed with the
  merge without being named. `SetReview` turns the review off for a
  repository, from its menu or with `gypaete repo review <name> off`.
  The window keeps "Merge" from the line of a worktree while its review goes
  on ([ADR-0064](adr/0064-merge-waits-for-the-review-at-work-unless-asked-not-to.md)):
  `review::at_work` says so from the step of the review and the state of
  the tabs (the reviewer runs and is not waiting, or the author's program
  runs while it has the points), and the question that merges several at
  once leaves out the same ones. `TogetherRequest::OnceReviewed` is the
  agreement given ahead to merge it once the review ends well: the daemon
  keeps it with the review in `ready.json`, for the commit that is ready,
  and when the review is no longer read, `reviews::goes_once_reviewed`
  decides, and the daemon begins a merge together of that one worktree, as
  a request of its own, which runs the check. Either way the agreement is
  spent.
- **Whose way a merge is in.** `in_the_way.rs` says, of each worktree that
  is ready, which other worktrees of its repository would conflict with the
  main working tree once it is merged, in a file where they do not now. It
  reads the answers that `combine.rs` keeps for each pair of commits, below:
  a listing runs no git for it. The pairs git was not asked yet are asked on
  a thread of their own, which then has the clients told that the worktrees
  changed, as for any change, and they list again. A new pair comes only
  with a commit, a worktree that becomes ready or a main working tree that
  moves. `Readiness.in_the_way_of` carries the names, and nothing while git
  was not asked.
- **Several merged at once**
  ([ADR-0044](adr/0044-worktrees-are-merged-together-once-tested-together.md)).
  `combine.rs` asks `git merge-tree` which worktrees go together, and keeps
  the answer for each pair of commits. `combine::largest_set` tries each on
  main, then each pair, the second on what the first makes with main, and
  takes the largest set where no two conflict, merged one after the other in
  the order of the list; of sets as large, that of the first ones in the list
  ([ADR-0063](adr/0063-the-most-worktrees-go-together-and-those-that-all-conflict-go-one-after-the-other.md)).
  A set that conflicts as a whole gives way to the next. For ten, that is 55
  runs the first time, and none when it is asked again; above 16 that go
  with main, they are taken in the order of the list. One left out is told
  with what it conflicts: main, one that goes, or all of them. The window
  shows that on its line, whether a button is there or not. When no two go,
  the button merges the one that goes and carries the others as ADR-0056
  says ("Merge 3 one after the other"). Those the user
  agreed to are put together with a merge commit for each, on no branch, in a
  folder apart. The executable file `.gypaete/check` of the main working tree
  runs there, after the setup script, in a session named "Tests". When it
  succeeds, the main working tree is brought forward to exactly that commit
  and the worktrees are removed; one that got a commit meanwhile stays. A
  script that changes a file git keeps, or that commits, has failed. When the
  main branch moved meanwhile, all is put together and tested again, once,
  and then the user is asked. `registry/together.rs` decides what comes next,
  and looks at the sessions after each event: nothing is polled. There is one
  such merge at a time in a repository. Meanwhile no other worktree of it is
  merged, and no agent is asked to take anything in.
- **What should not leave the computer** is looked for by `leaks.rs` in what a
  merge or a push would add. It is told, and refuses nothing: the daemon still
  does any merge or push it is asked for, and it is the window that looks before
  it asks, and shows the kind and the place of what is found, never what it is.
  A merge asked for while it is still looked at goes once nothing is found, or at
  once if the user agrees again; when something is found, or it could not be
  looked at, it stops at the question.
  - `Leaks` says who looked, by which rules of the repository, which files were
    not read, and why it could not look, so that nothing found is never taken for
    more than it is. `leaks/passed-over.toml` has the patterns of the names that
    Betterleaks 1.10.1 passes over, which it does not report: to be copied again
    when it is updated. The files that nobody expects to be read, as pictures and
    lock files, are told apart from the others. A repository with rules of its own
    is looked at once more without them, only to count what they leave out.
  - `PushBranch` can name a commit: that one is pushed, whatever the branch became,
    and `Pushed` says how many come after it. The window names the one that was
    looked at.
  - What is looked at is named by commits: that of the worktree less the main one
    for a merge, and for a push that of the branch less all that git last heard
    of the remote. What a merge commit adds is what its sides do not make by
    themselves (`--diff-merges=remerge`).
  - Betterleaks runs on them in the main working tree, with its rules and those of
    `leaks/rules.toml`, given in its environment. A repository with rules of its
    own has them followed as they are, and a second run looks with ours alone,
    less what those pass over everywhere. `--validation=false` keeps it from
    asking online whether a key works, and `--redact=100` takes what it found out
    of its report, of which only the rule, the file, the line and the commit are
    read.
  - `.gypaete/scan` of the main working tree, never that of the worktree, takes its
    place. It is given the commits as arguments: no shell reads anything of the
    repository. Its environment is that of the window that asks, when it is on the
    same computer, and otherwise that of the daemon.
  - The words of the user are looked for by the daemon itself, in what
    `Git::added` reads of `git log`, line after line. As for Betterleaks, the
    attributes of the repository do not count, with git 2.41 or later: a file
    whose own hide its lines from `git log` is read. Betterleaks reads neither the
    messages of commits nor the names of their authors, so that only these words
    are looked for in messages, and nothing in the names of authors.
  - All of it has 30 seconds, whether or not a program closes its outputs. The
    whole process group is ended then, and also what a program leaves behind when
    it ends. Its temporary files go in a directory of its own, which is removed.
    What is read of a program is bounded, and what it writes is not logged.
  - Several merged at once are looked at again once tested, just before the main
    working tree moves, less the commits whose leaks the user had in front of
    them (`MergeTogether.seen`). Something found there makes the merge wait, as
    for a repair to review. That it could not be looked at does not: nothing
    leaves the computer yet, and the push looks again. `MergedTogether` says it,
    and the window tells it with the merge.
- **When their tests fail**, the main branch has not moved. An agent can be
  started in the folder apart, with the end of what the tests printed and what
  each branch was for. It says that it is done with `gypaete ready`, and the
  tests are run again. What it committed is for the user to review before
  anything is merged; when it changed nothing, as for a test that fails now
  and then, the merge goes on by itself.
- **Those a merge made late**
  ([ADR-0033](adr/0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)).
  After a merge, the worktrees of the repository that were ready
  and that it made late form a line, in the order they are listed in. A
  merge is any move of the main working tree on its branch, made by Gypaete
  or with git: the daemon notes where it is at each of its listings, which it
  makes after each turn of an agent in the repository and when a client was
  shown it elsewhere. Only those that conflict with it, or that cannot be
  tested apart, are late in this sense
  ([ADR-0057](adr/0057-a-ready-worktree-stays-ready-when-main-moves-on-without-a-conflict.md)).
  The agent of the first one is asked, in its terminal, to take in the main
  branch, to resolve the conflicts, to run the tests, to commit and to run
  `gypaete ready` again. The next one has its turn once that one is merged,
  by the user: nothing is merged for them. The line stops, and says why, when
  the session of the agent is stopped, when there is none, or when it ends
  its turn without the worktree being ready; nothing is started without the
  user. `updates.rs` keeps the lines, in memory. `messages.rs` writes the
  message, and knows nothing of worktrees: it holds one for as long as the
  agent works or waits for an answer, as something the user just sent has not
  begun, and as its terminal does not show an empty line, which it follows
  as a client does and only then. It writes it as one paste with its Enter,
  in one piece.
- **What is off topic**
  ([ADR-0031](adr/0031-an-agent-proposes-a-session-for-what-is-off-topic.md)
  and [ADR-0038](adr/0038-a-request-goes-to-the-agent-on-its-subject.md)).
  `gypaete propose`, typed by an agent in its session, lists the other agents
  and worktrees of the repository, what each is about, and how to pass a
  request on. Typed again with what it is about and a message
  on the standard input, it does one of three things. `--to <session>` hands
  the request over to the agent of that session, without the user having to
  do anything: `handovers.rs` keeps what is told of it, in `handovers.json`,
  and `messages.rs` holds the message until that agent is at rest and its
  line is empty, again after a restart of the daemon. With `--now` an agent
  at work does not wait to be at rest: the hook that follows each group of its
  tools (`PostToolBatch`) is answered with the message, which Claude Code gives
  its model before it goes on. Nothing is typed in its terminal, where a dialog
  could have opened and taken Enter for a yes. It is how an agent asks another
  one to change direction or to stop; it cannot stop it, and no session is
  closed without the user. The message says that what the user told that agent
  directly comes first. Claude Code 2.1.358 was asked to stop so in two tries,
  on throwaway repositories: without its screen it stopped after its second
  step of nine, and in its terminal, with Haiku 5.5, after its fourth of nine.
  An agent that takes no other step is given it at rest. Tasks
  it left in the background do not hold it, as they do not hold the comments
  of the user. Only Claude Code can be handed one. `--in <worktree>` proposes
  to the user to start an agent in a worktree that has none, and `--name
  <name>` in a new worktree made from what the main working tree has checked
  out. Nothing starts until the user says so in the window. Both need
  `--agent`, `--model` and `--effort`
  ([ADR-0042](adr/0042-a-proposal-says-what-it-runs-with.md)): the list also
  says what there is to choose from, and to take the least that does the task
  well, with the agent's own program unless the user named another. The daemon
  refuses an agent the user does not keep, and an effort the model does not
  have. `gypaete-agents` has the models of Claude Code in its code, and reads
  those of Codex in the file it keeps them in. The daemon keeps what is
  proposed in `proposals.json`, until the user starts or dismisses it
  ([ADR-0061](adr/0061-what-waits-for-the-user-is-kept-on-disk.md)): through a
  restart of the daemon, and while the session it came from is stopped, where
  it is shown and can be started. When that session is closed it waits in the main working tree of the
  repository: the listing of the worktrees carries it there, with the
  worktree it came from, and its agent is told nothing of it any more. Claude Code and Codex are told
  when to do it as their conversation starts, in any working tree of a
  repository Gypaete knows: for a request that has nothing to do with the
  conversation and that can be started on without having read it, or that
  speaks of something that is not there, and not in the place of their own
  subagents. In a few tries on a throwaway repository, Claude Code did all
  three, and did a follow-up where it was. Codex is answered the same, which
  was not tried.

  When the user dismisses a proposal
  ([ADR-0047](adr/0047-an-agent-is-told-that-its-proposal-was-dismissed.md)),
  the agent that proposed it is told, if it is Claude Code and its session
  is not closed: once it runs again, when it is stopped; one that is replaced by another of the same name tells nothing. With the reason the user gives,
  `messages.rs` writes it a message as soon as it is at rest, which takes
  along those dismissed without a reason that it was not told of yet.
  Without one, nothing is worth waking it: the hook that reports the start of
  its next turn says it can hand the agent a note, and the daemon answers it
  with one, which Claude Code takes as context of what it is asked. A hook of
  before does not say so and is answered as before, and the note waits for
  the next one. Either way the agent is told that there is nothing to do
  again for it, and `gypaete propose` tells it beforehand that it would be.
  What it is still to be told is kept in `proposals.json` too, and a daemon
  that starts holds again the messages of a reason.

  One agent for each topic: `--topic <name>` says which one a proposal is for,
  and a new worktree that has the name of a topic is for it without that. Who
  is on a topic is said in one place, `topic_of_worktree` of `gypaete-topics`,
  for the daemon and the window: the worktree whose branch the files of the
  topics tie to it, or else the one an agent was started in from that topic,
  which `CreateSession` names and `started_on.rs` keeps. `on_topic.rs` has who
  is there: agents, stopped ones too, worktrees without one, and what is
  proposed. A worktree that is merged does not count, be it said ready before
  or not, unless an agent is at work there. A thread looks them up before a
  proposal is taken in, here and on the paired computers, which are given two
  seconds: one that does not answer does not count. With somebody there the
  proposal is refused, and the answer says who and what the agent can do,
  unless it gave `--beside`: the user is then told who is on it. What waits is
  looked at again when an agent appears or a session is closed, here or there:
  a proposal whose topic an agent came on is taken away, and `messages.rs` has
  its agent told, with all that it had written. One that the window starts on
  another computer is held first (`HoldProposal`), until the window says what
  came of it or is gone: the agent that appears there is then not taken for
  somebody else. The other computers are asked to tell of their sessions only
  once a proposal for a topic waits, since that crosses the network each time
  one of them changes.

- **What waits for the user**
  ([ADR-0043](adr/0043-what-waits-for-the-user-is-kept-in-one-panel.md)).
  `gypaete ask`, typed by an agent in its session, reads a context and one to
  four questions with their choices on the standard input, and returns at
  once. `--read <file>` keeps the text of a document with it, and
  `--answered <number>` says what the user decided in the terminal. An
  agent takes back one of its open questions with `--withdraw <number>`, or
  asks another in its place with `--replaces <number>`; what it takes back or
  replaces stays among what is over, with why or by what
  ([ADR-0054](adr/0054-an-agent-keeps-what-it-asks-up-to-date.md)).
  What `ask` answers lists the other open questions of the session. As a
  turn of the session ends, the daemon reads again the files of its open
  questions; one that changed is marked, and the `Stop` hook of Claude Code
  answers with it, which makes the turn go on.
  A worktree whose agent has not had its answer is never merged without the
  user: a merge carries the numbers of the questions they knew of, and
  `that_stops` finds any other, before the tests, after them and in each round
  of a set ([ADR-0068](adr/0068-a-worktree-that-waits-for-an-answer-never-goes-by-itself.md)).
  `gypaete follow` adds a point to follow. `questions.rs` keeps them, with the
  last hundred of a project that are over: a change is answered once it is on
  disk, by a thread that only writes them, and is undone and refused when it
  cannot be written. An answer goes the way of a request that is handed over,
  through `messages.rs`. One that was not written when the daemon ended is
  held again by the next. A session has five open at most. Any program of a
  session can ask; only Claude Code is told of the command as its conversation
  starts, and only it can be given an answer. In three tries on a throwaway
  repository, with what it was told before 2027, Claude Code asked nothing for
  a plain task. For one that needed a decision it asked once by itself, and
  once only after the user said that the decision was theirs. It was then given
  the answer, and went on with it.
- **What agents explain**
  ([ADR-0049](adr/0049-an-explanation-is-told-on-a-sheet-beside-the-terminal.md)).
  `gypaete tell "<title>"`, typed by an agent in its session, reads an
  explanation in Markdown on the standard input, 64 KiB at most, and returns
  its number once it is on disk. `questions.rs` keeps the sheets with the
  questions, the last hundred of a project, and when each was first seen; one
  told again by the same session under the same title takes the place of the
  one before. The window reads its text as that of a document, and says when
  it was on the screen of the active window. Only Claude Code is told of the
  command as its conversation starts, in two sentences.

### Auto-mode

Topics that were ticked go through in batches
([ADR-0070](adr/0070-auto-mode-starts-topics-in-batches-and-merges-them.md)).
It is the daemon of one computer that leads, without an agent above the others.

- `registry/auto.rs` decides what is next, after each event but those that only
  show a terminal. Where a topic is comes each time from its session, its
  review, what its agent asked and the last listing of the worktrees, and not
  from what was last thought of it. A listing begun before a turn ended is not
  believed: it would miss what was just said to be ready.
- `auto/look.rs` is what takes git, on a thread: which topics can go, which
  files work under way changed by 20 lines or more, and what keeps a worktree
  from being merged: a file that guards the merges, a record still proposed,
  something to decide, or a topic that was not brought up to date. This last one
  is written to its agent, once.
- `gypaete-agents/src/foresee.rs` is the Claude Code that says which files each
  topic would change. It has the tools of a reviewer, which write nothing, and
  ends with `gypaete foreseen`. It is not asked for one topic alone.
- `auto/batch.rs` takes the most topics where no two share such a file, those in
  Markdown left out. One that cannot be told goes alone. When work under way
  takes what each of them needs, the first goes all the same.
- What is ready goes through the merge together of ADR-0044, with its check.
  What conflicted is late then, and its agent takes the main branch in as after any
  merge. A check that fails is repaired once; the repair goes without the
  user only when its review ends well and it touches no file that guards.
- What its agent changed once the task had its three reviews was read by nobody:
  `ready.json` keeps that (`unread`), and it is left to the user. So is a repair
  that proposes a record or asks something, even while it is being reviewed.
- An agent that has not begun when another of its batch is done holds nobody
  back, nor does one that ended. A program of the user in a worktree holds that
  worktree, which would be closed with it.
- "Stop now" while worktrees are put together gives the merge up as soon as
  nothing is being done there, before its tests and before the main branch moves.
- The reviewer of such a worktree is told its topic, and that its steps, the
  roadmap and the guide have to follow.
- A limit of the subscription used at 90% holds the next batch: a thread waits
  once, until the time at which that limit starts again.

It is asked for with `AutoRequest`, and `auto.proto` has what is told of it. Only
the computer that leads has its agents: starting some on the others is planned.

### In the window

**Exists today**
([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md)).
The list of the desktop application is a tree. "Terminals" comes first: it
holds what is in no repository. Then each repository the daemon knows has
a line with its name, and under it its main working tree, then its
worktrees, each shown by the branch it has checked out and tied to what is
above by a line, as `tree` draws one. That line is of a colour that the
heading above the tabs of a worktree has too, with the word "worktree":
what is done in a worktree does not touch the main working tree, and it has
to be seen which of the two is shown. Where the tabs have less than 480
pixels, the heading is the branch alone, in that colour: what the list says
already leaves its room to the tabs and to the buttons of the window.

A place of the list holds tabs: its sessions, each an agent or a shell,
above the terminal of the one that is shown. The line of a place says how
far its branch is from its remote, after its name, how many tabs it has
when there are several, in a small square at its end, and the most pressing
of what they say. The tabs counted are its pages, stopped ones included
(ADR-0063). A click on the line shows the place, with the tab that was looked at
last there. A tab is drawn as a place of the list is: purple where the user
is, gold where an agent waits, and with a purple edge when it shares the
screen with the one that has the keys. Its mark is the only one on it: the
sign an agent puts before the title of its terminal, as Claude Code does, is
left out.

The tab of an agent also has the colour of that agent: a light tint under its
name, and an edge on its left, which stays when the tab is gold. The tab of
an agent that is shown is all of the colour of that agent, in the place of the
purple, which would hide its edge. Claude Code is orange and Mistral Vibe has
the bands of its logo, from yellow to red, both as their makers publish them. Codex and OpenCode have no colour
of their own in their brands: Codex has the magenta that its terminal
interface keeps for it, OpenCode a grey chosen here. The agent is known by
what the session was started with: one that is typed in a shell leaves the
tab as that of a shell.

Tabs that are too many for the bar have only their mark, then scroll, and the
one that is shown is brought into sight. From the list and the tabs:

- **A worktree is made** with the `+` of the line of a repository. Its name
  is asked, with one that the daemon proposes already in the line: Enter
  agrees to it, and what is typed takes its place. The worktree and its
  branch are called by it, and a branch that is new starts from what the
  main working tree has checked out. The agent that is preferred is started
  in it, or a shell when none is. The menu of a right click on that line
  offers the same with each agent that is offered and with a terminal.
- **A tab is opened** with the `+` above the tabs: an agent that is offered,
  or a terminal. Ctrl+Shift+T opens a terminal in the place that is shown.
  Outside of the repositories a tab starts in the home directory, and the
  `+` of the line "Terminals" opens a terminal there. A place that has no
  tab offers the same in the middle of the window: a terminal, then the
  agents, which work in that place. In the main working tree of a repository
  "New worktree" comes first, and does what the `+` of the repository does.
- **A task is started** with Ctrl+Shift+N, or from the menu of the line of
  a repository. It asks for a branch and a command, for one of the
  repositories the daemon knows. A branch that has a worktree is joined,
  and the branch of the main working tree is one: `main claude` starts
  Claude Code there, as an agent, without a new worktree. The line is
  edited where its cursor is, and the clipboard is pasted into it with
  Ctrl+V. The command is split into words as a shell would for the simple
  cases: quotes keep an argument with blanks together, which is how an
  agent is told what to do.
- **A branch is given another name** from the menu of the line of its
  worktree: the name is typed in a line that starts as the one it has. The
  worktree stays where it is.
- **A session that an agent proposes** is shown at the top of the terminal
  of that agent, as wide as it
  ([ADR-0063](adr/0063-a-proposal-is-shown-in-the-terminal-of-its-agent.md)):
  in its own tile when several terminals share the screen, where only its
  rows change, and above all of them for what a closed session proposed in
  the main working tree. It has half of that height at most, and scrolls
  beyond; in a narrow tile its buttons go under what it is about. It shows
  what it is about, the agent, the name of the worktree and the whole
  message, and, when somebody is on its topic already, who. The button that starts it says
  the model and the effort, as in "Start Opus, high", in the color of the
  agent; it leaves on the screen what is there. The arrow beside it opens a
  menu to change the computer, the agent, the model and the effort, for this
  proposal only, which stays open while they are chosen. On another computer, the
  daemon there is asked for a session as for any other, in a branch whose name is
  free (`CreateSession.fresh`), and the daemon here then forgets the proposal
  without telling the agent that it was dismissed (`DismissProposal.started`). "Dismiss" forgets the proposal, and
  the box beside it, "Reason", says why to the agent that proposed it: it
  takes the keys once it is clicked, Enter dismisses with what is written
  there and Escape gives the keys back to the terminal. No other key does any
  of it.
  While its terminal is not on the screen, its tab says "proposes", or
  "proposes 2". From another place, the line of the worktree says that
  something is proposed, unless an agent waits there.
- **A request that is handed over** is shown between the tabs and the
  terminals, across all of them, in both
  worktrees. Where it comes from: where it goes, why it is not given yet,
  then that it was, until "Dismiss". Where it goes: the same until it is
  written. "Withdraw" takes it back until then, "Show" leads to the agent it
  is for, and "Start its agent" starts a session that is stopped. One whose
  agent was closed first says that it was not handed over, on the line of the
  worktree it comes from too.
- **A second agent in one folder** is said in the same place, on the tabs of
  both: the name of the other, and that each can overwrite what the other
  writes. Nothing is prevented and no key is taken. It is said until one of
  them is closed or ends, or until "Dismiss", and then again once another agent
  is opened there. The folder is the working tree, wherever in it they were
  started, and the same directory outside of every repository. Terminals and
  sessions that are stopped do not count.
- **What waits for the user** has the open eye, in gold, on its line, in the
  folded list and on its tab: an agent that cannot go on, "waiting" with what
  for, and a question that is open, "asks" with its title. "Review" and
  "Merge" stay beside it. The check is only for what was said to be ready. A
  turn that ended without that has still lids, half closed, and "turn over";
  an agent that was asked nothing yet has them wide open. The eye at the
  top of the list counts them all, once for each session, as the icon does.
- **A worktree that is ready to be merged** says so on its line, with what
  was done and the mark of what is done, or that the main working tree moved
  on since. An agent that works or that waits there is told first. "Mark as
  ready to merge" and "Mark as not ready", in the menu of the line, do by
  hand what `gypaete ready` does; the reason of a refusal is shown.
- **What changed is read** in the tab "Changes", the first one of every
  working tree, which Ctrl+Shift+D opens and closes, or with "Show changes"
  in the menu of the line. The files are one after the other, what is
  committed first and what is not after it, each with its lines and their
  numbers before and after; a list of them is beside where there is room. A
  file is folded by a click on its name, and one of more than 1000 changed
  lines is folded at first. They are to
  the right of the terminals, which keep the keys until the changes are
  clicked
  ([ADR-0036](adr/0036-the-changes-are-beside-the-terminal.md));
  their edge is dragged. Ctrl+Shift+F, or a button, gives them all the room
  and takes it back, and a window that is too narrow for both only shows
  them. The first words of the agent are above when its terminal is not on
  the screen, with a button that leads to its tab. It compares again when an agent ends its turn
  or the daemon changed something, and with "Refresh". The arrows go from
  line to line, PageUp, PageDown, Space, Home and End through the page, N and P from file to file, Left and
  Right fold and unfold, R compares again and Escape closes the
  changes. Only the rows near the screen are drawn, and the lines of a file
  are asked for when it comes near.
- **A question is shown beside the agent that asks it**
  ([ADR-0046](adr/0046-a-question-is-shown-beside-the-agent-that-asks-it.md)).
  The window does not keep whether the panel is open: it works out each time
  which question to show, the one the user asked for, or else the first of the
  session that is looked at, unless the changes are open, there is no room for
  both, or the user closed it while staying on that session. It takes the
  place of the changes on the right, which come back when it goes. A question
  that is not shown has a gold button among the tabs. "‹" and "›" go through
  those of one agent. Each
  question has a choice, other words or both, and all those of one command are
  sent together, with the button or Ctrl+Enter. The panel then says why the
  agent was not given the answer yet, with "Take back", and offers to give it
  again when the agent did not start on it. When its session was closed, the
  answer goes to another agent of the project, chosen in a menu, or is copied.
  "Put away without an answer" is in the menu of the line, and "Bring it back"
  undoes it. The terminal keeps the keys when the panel opens. The desktop is
  notified of a question, by the icon when there is one, unless its session is
  the one looked at in the active window, or the list of all that waits is
  unfolded there.
- **All that waits for the user** is under the pill at the top of the list,
  which is there when something waits, or, without gold, when points are
  followed. It counts what the user has to decide, or else the agents that
  cannot go on. A click, Ctrl+Shift+Q where the agent on the screen asks nothing,
  or the gold count of a project unfolds it, over the list: what
  is to be decided in every project, the questions of closed sessions too, the
  agents that cannot go on,
  the points to follow, with "Add a point", and what is over, folded. A click
  outside or Escape folds it. The
  questions asked before a tab is closed, or a worktree merged or removed,
  say how many are left open.
- **A sheet is read beside the agent that told it**
  ([ADR-0049](adr/0049-an-explanation-is-told-on-a-sheet-beside-the-terminal.md)).
  `workspace/sheets.rs` keeps which one is open until it is closed or another
  session is looked at, and opens by itself the last one of the session that
  is looked at when it was never seen, unless the changes are open or there is
  no room for both. A question comes before it, unless the user opened the
  sheet. "Sheet" among the tabs opens it again, with a dot while the last one
  is new. `prose.rs` lays out its Markdown, tables included, and
  `prose/selection.rs` lets what it draws be selected: each run of words that
  is drawn keeps its layout, which the pointer is hit-tested against, and
  draws the part of it that is selected.
- **A branch is told from its remote.** The line of a place has how many
  commits it is to push (`↑`) and to pull (`↓`). Under its changes, a bar
  says it in words, with "Push" or "Pull" when it would not be refused, and
  "Fetch". The menu of the line has them too, "Fetch" only on that of the
  main working tree. While it is connected the window has the remotes
  fetched every five minutes, which the settings turn off.
- **Lines are commented on.** A click on a line, a drag over several, or C or
  Enter on those the arrows chose with Shift, opens a box under them. Enter
  keeps what is written, Shift+Enter starts a line, Escape leaves it as it
  was; a click on a comment opens it again, to change or delete it. The
  comments of a worktree are counted under its changes, with a button that
  sends them all to its agent, or one for each agent when there are several;
  Ctrl+Enter does it when there is only one. While that agent works or waits,
  the button is off and the reason is said. A comment leaves the page once
  the agent it was sent to works; until it is sent it is kept, also when the
  window closes, and follows its lines when the changes are compared again.
- **What is not committed is committed** from a box under its heading, in
  `workspace/review/view/commit.rs`: Enter or "Commit" sends all the paths
  listed there with what is written, Shift+Enter starts a line. While an agent
  of the place is not at rest, as the window knows it, the button is off and
  the reason is said; the daemon checks again. What git refuses is said under
  the box, which empties once the commit is made, and the changes are
  compared again.
- **One that a merge made late** says so on its line: after which other it
  is to be updated, what its agent is waited for, that it takes in the main
  branch, or that it was not updated and why. Where it is shown, a band
  between the tabs and the terminal says the same, with "Start its agent" or
  "Ask again" where the line stopped for that, "Leave out", and "Stop all"
  when there are others. The menu of the line has them too, and "Ask its
  agent to update it" for one that is late and in no line.
- **Those that go together** are tied to the main working tree by a thick
  green line, as soon as two that are ready can be merged at once, and the
  line of the main working tree has the button "Merge 2 together". Nothing
  has to be opened or read first
  ([ADR-0055](adr/0055-a-merge-asks-no-hidden-review-and-says-what-each-agent-said.md)):
  only one where an agent is at work, or with comments that were not sent,
  is left out. One that is left out says why, or which one it conflicts
  with. The question lists them with a box each, what each agent said with
  `gypaete ready`, "Changes" and "Last words", with a gold dot while those
  were not read; both leave the question, which the same button brings back
  as it was left. Those that cannot go have the reason; to untick one can
  free another. Where `.gypaete/check` is missing, it offers to have an agent write
  it instead. Then "Merging into main" is in the list, with a page that says
  what each brings, which step it is at, and what the user can do next. For
  as long as it lasts, the worktrees it puts together are drawn right under
  that line, one step further and tied to its mark by the same green line,
  and each says what it brings. This makes ADR-0044 more precise: the line of
  the merge does not name them, since they are under it. Their order, chosen
  by dragging them (ADR-0041), is not changed: they go with the line when the
  merge succeeds, and are back at their place when it is given up, or when
  one that got a commit meanwhile stays. They are not dragged meanwhile, and
  one dropped on the merge goes first of the others. In the folded list they
  follow its square, with a green line under each. A
  notification tells when they are merged, or when something waits for the
  user. The window does the asking (`together.rs`), because it knows what is
  shown and what was read.
- **Those that conflict go next, by themselves**
  ([ADR-0056](adr/0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md)),
  when the box "Then merge those that conflict" of that question stays
  ticked, which it is unless the user unticks it. The window names them in
  the request, with the commits it showed; the daemon keeps them, with the
  set, in `together.json`. Once the first set is merged, their agents are
  all asked at once to take main in, in one merge commit that changes only
  what conflicts. When every one of them answered, git looks at each that
  is ready again (`combine::check_resolutions`): the commits agreed to are
  still in its branch, what came after is nothing but merges of main, and
  `git show --remerge-diff` finds no file changed beyond those `git
  merge-tree` finds in conflict. Those that keep to that and go together are
  put together and checked as a set of their own, and main moves if the
  check passes; one that conflicts with another of them waits for the next
  round, and there are two at most. One that goes beyond the bounds stays,
  ready for the user to merge, and its line says why ("not merged by
  itself"), until it has another commit. When the check of such a set of one
  fails, its agent is asked once, in its worktree, with what the check
  printed, and the set is given up: what the agent repairs is beyond the
  bounds, so it is the user who merges it. The notification of each round
  names the files each agent resolved. A merge that the user asks for, of
  one or of several, ends what goes on by itself in that repository.
- **It is merged on the word of its agent.** Once no agent there works or
  waits, its line has a button "Merge", and so does the bar above its tabs
  (ADR-0055). Comments that were not sent make it "Review", which opens
  them. Its question says what its agent said with `gypaete ready`, beside
  "Changes" and "Last words", as a row of the question above, and that the
  last words were not read when they were not. What an agent said last is
  read when its terminal is on the screen of the window that is active. The
  window still notes which commit had its changes opened, for what an agent
  repaired in a merge together, which the user reads first unless its
  reviewer found nothing that blocks. The question is
  answered with Enter: the worktree is merged and removed with its tabs, and its
  branch is deleted, unless the box for it is unticked. Nothing has to be
  ticked: a terminal that still runs there is ended, and the question says
  so. It is taken back if an agent there is given something to
  do meanwhile.
- **Its review** (ADR-0058) is said on its line instead, by `review.rs` of
  the window: "ready · being reviewed", then "reviewed · nothing blocks" or
  "reviewed · 2 points open", or "ready · not reviewed". The question of the
  merge says it as the review in words does, below. A reviewer at work holds "Merge" back neither
  there nor in a merge together, where a worktree whose review is not over,
  or left points open, is not ticked at first, with that reason. Its last
  words are not among those to read.
- **The review in words**
  ([ADR-0059](adr/0059-a-review-in-words-tells-what-was-checked-from-what-is-claimed.md)),
  its first step. On a worktree that is ready, the tab "Changes" is called
  "Review", with a gold dot while the page, as it is now (its commit, and
  when its review came to where it is), was not on the screen of the active
  window. The side then has two faces, "In words" first and "The code",
  which is the page above unchanged. `review/page.rs` of the window makes
  the page from what the daemon says, and draws nothing: the line and the
  card of `gypaete ready`, the verdict of the reviewer when it counts, and
  what `ListChanges` tells of git (`touches` and `untouched`, named by the
  file `.gypaete/areas` of the main working tree, or the one kept on this
  computer, read by `areas.rs` of the
  daemon; whether there is a `.gypaete/check`; how many commits came after
  the one the reviewer read). Each thing it says has who says it: Gypaete,
  the reviewer, or the author, whose words are in the italic face of the
  font of the window. `workspace/review/view/words.rs` draws it;
  `workspace/review/fix.rs` hands a point, or what the user wrote at the
  bottom, to the agent that said that the worktree is ready, with
  `TellAgent`, only while it is at rest, as comments are. "It does not
  matter" sends nothing. `pictures.rs` of the daemon draws the window: once
  `gypaete ready` is accepted, and whenever the worktrees are listed, it
  asks, for each worktree that is ready, for the fingerprint of what
  `.gypaete/pictures-from` names at its commit and at the commit of main
  it starts from (the objects git has at those paths, with the script), and
  queues what was not drawn: main in a clone of the repository in the data
  directory, which shares its objects and has its git beside it so that its
  build directory is its own, then the worktree, which must be as it was
  before and after, then the comparison of the two, with the `image` crate.
  One job at a time, on a thread of its own, the script under `nice -n 19`
  and `timeout`; a job that finds nothing to do tells no one, so that
  listings and jobs do not chase each other. Pictures are kept by
  fingerprint in `pictures/<repository>/` of the data directory, with
  `compared.json`; `Readiness.pictures` says where they are, and
  `ReadPicture` gives one PNG, from this computer or another.
  `workspace/review/view/pictures.rs` reads the two of the scene shown and
  outlines what changed. In the question of a merge, of one worktree or of several,
  `workspace/review/rows.rs` gives the row of each that is ready the same
  words: the first sentence of what changes for the user, with its mark,
  then how many points are to look at, in gold, or "Nothing to watch", and
  the pictures in one line; its button is "Review", with the same dot.
- **A worktree that was merged or removed with git**, by an agent or by hand,
  says "merged", when it had been said to be ready, or "removed", when it
  still has tabs. A bin is there in the place of "Merge", to remove it or to
  close its tabs. One that is merged has it at once: the question says, when
  it is so, that its agent said something that was not read. One that is in the main branch without having been said to be ready
  says nothing: it cannot be told for sure from one whose work begins.
- **Each tab is a page**
  ([ADR-0063](adr/0063-a-tab-is-a-page-and-a-new-tab-opens-a-page-of-its-own.md)),
  which holds one terminal or several that share its room. Every session of
  a working tree is on one of its pages (`pages.rs`), and one that no page
  holds, because it was opened from anywhere, or before the window, gets a
  page of its own at the end. Showing a terminal shows its page as it is: a
  click on a tab, a notification, the list of what waits, a merge. Each page
  gives the keys back to the terminal that was looked at last on it.
- **Terminals are put together** by dragging a tab onto a terminal: it goes
  on the side of the edge it is nearest to, with all the terminals of its
  page, and where it would go is shown before it is let go. A terminal has
  no middle. Dragged to a side of its own terminal, the tab of a page that
  holds one terminal goes on that side, and another page has the rest: the
  one that was looked at last, or else the nearest. It is named there before
  the tab is let go. Held 0.6 seconds over the middle of the tab of another
  page, what is dragged opens that page, and is dropped on one of its
  terminals; let go there at once, it goes beside the terminal that has the
  keys on that page, at its right where it is wider than high and under it
  otherwise. Ctrl+Shift+O and Ctrl+Shift+E open a terminal at the right of
  the one that has the keys, or under it.
- **Terminals are taken apart** by their bar, a line above each terminal of
  a page of several with its mark and its name. Dragged between two tabs, or
  after the last one, a line shows where it goes, and it is a page of its own
  there; "Move to a page of its own" in its menu puts it just after its page.
  A tab dragged between two others is put there. "Close page" in the menu of
  the tab of a page of several asks first when a program still runs there,
  and names them.
- **The tab of a page of several** has the mark of each of its terminals, in
  their order on the page, and the name and the colour of the agent of the
  one that has the keys. It is drawn as waiting when one of them waits.
- What is between two terminals is dragged to give one more room, never so
  far that a terminal has fewer than twenty columns or five rows, and a
  double click there gives all those of the row or column the same. A line
  along the top marks the terminal that has the keys. A click in a terminal
  gives it the keys, Ctrl+Shift and the arrows give them to the terminal on
  that side, and Ctrl+Tab goes from page to page. A page that is drawn so
  small that one of its terminals would have fewer than twenty columns or
  five rows shows the one that has the keys alone, under the bars of all of
  them in one row; it is measured as it is drawn, and the arrangement comes
  back with the room. A terminal that is stopped says so where it would be,
  and a click there starts it. The pages, their order and their
  arrangements are kept by the window in `window.json`; an arrangement kept
  before pages is read as one page, put where its first terminal was among
  the other tabs.
- **A repository is added**, with the folder dialog of the desktop: any
  folder inside the repository will do.
- **A repository whose folder was moved** says so in the place of its tabs,
  and offers to look for it, with the same dialog. Nothing is started there
  meanwhile. The click on a line of the list is what has the daemon look
  whether its folder is still there. The place of a worktree whose folder is
  gone says so too, and only its removal is offered.
- **A tab is closed** from the menu of a right click on it, or with
  Ctrl+Shift+W for the one that has the keys. When its program still runs
  this is asked first, and Enter answers. The tab of a terminal also goes
  when its shell is left. The place stays shown, with the tab that was
  beside it, or with none.
- **A worktree is removed** from the menu of its line, with its tabs, after a
  question that says whether what was committed there is in the branch of
  the main working tree, or how many commits that branch lacks, and how many
  tabs are active and how many are not. When some
  are, a box has to be ticked before Enter or the button does anything; a
  tab that is opened meanwhile unticks it. It is never forced from the
  window: a worktree that holds modified or untracked files is kept, with
  its tabs, and the reason is shown. When it was the place that is shown,
  the main working tree of its repository is shown instead.
- **A repository is forgotten** from the menu of its line, after a question
  that Enter answers. Nothing is deleted: its folder, its worktrees and its
  branches stay, and what runs there goes on.
- **A repository is moved** by dragging its name, in the wide list as in the
  folded one. Over another repository it takes its place, which a line shows
  before it is let go; above them all it goes first, and under them last. The
  daemon keeps the order, so every window has it.
- **A worktree is moved** in the same way, by its line, or by its square in
  the folded list, among those of its repository. Over the main working tree
  or the name of the repository it goes first; it has no place in another
  repository. In the folded list the line that shows where it goes is upright,
  between two squares, and its name is shown beside them. A press that is let
  go on the same line is a click, also when the pointer moved a little.

A click on the name of a repository opens **the page of the project**
([ADR-0065](adr/0065-a-project-opens-on-a-page-of-its-own.md)), in the place of
the terminals; the sign before the name folds the repository. In the folded
list a click on the upright name opens it too. Without topics it has, from its top: the
last commit, a bar for each of the last 84 days and a few numbers; what waits
for the user, when something does; the working trees with their agents; the
other branches, those that are merged by their names only; and the README. The
order is one constant (`SECTIONS` in `workspace/project.rs`), and each part is
a function of its own. While it is shown, the place is the main working tree of
the repository, whose tabs are above it.

What waits, the working trees and the agents are what the window knows
already, of every computer that has the repository. The rest is asked of one
daemon, that of this computer when it has the repository, by `ReadOverview`:
at most 60 branches, those committed to last, and 256 KiB of README. It is
asked when the page opens, and while it is open when the worktrees of the
repository changed, when an agent there stops working, and when the window is
active again: never on a timer. A commit made in another program is therefore
seen at the next of these. A daemon of before does not know the request: the
page says so, and shows what it can.

In a project that has [topics](#topics) the page begins with a sentence on how
the work stands, then what waits, the topics as a graph or as a board, the topic
that is looked at beside the agents at work, and the working trees, those on no
topic apart. The last commit, the days and the numbers come after. What each
topic needs, lacks and opens the way to is worked out by `roadmap`, and where the
cards and the links are by `layout`, both in `gypaete-topics` and without any UI
type: links go between the cards, never under one. The window only draws them
(`workspace/project/graph.rs`), and works them out again when the files, the
agents or the width changed. An agent is on a topic when its branch has the name of the
topic, or when the file names its branch. Nothing on the page is
done without the user: starting an agent opens the prompt for a new worktree,
which shows the first request that will be sent.
"Start several" (`workspace/project/several.rs`) asks for topics instead, nine at
most, and makes a session for each, one after the other and away from the UI
thread. What to run them with goes as the `choice` of `CreateSession`, without a
proposal: the daemon then starts that agent on the message that is its only
argument. A daemon from before that starts it with its usual model. A topic whose
worktree has an agent is not offered, be it one that has not said anything yet.
When it opens it asks the daemon which of them should merge without a conflict
(`AutoRequest::Foresee`), as ADR-0070 has it. The daemon
(`registry/auto/foresight.rs`) plans and groups them as it does for a batch of
auto-mode, with the same agent that only reads, and starts nothing on them. The
answer is `Auto.foresight` of the main working tree, and carries the mark that the
window gave its request. It is kept in memory, and is of use until the main branch
moves or a topic it was not asked about comes; what work under way changed is
looked at each time.
"Auto-mode" (`workspace/project/auto.rs`) uses the same dialog, and the strip
above the topics shows `WorktreeInfo.auto` of the main working tree, which is
all the window knows of it.

**What is set up in a project** is worked out by the daemon, in `setup/`, and
the window only draws it (`workspace/project/setup.rs`, `version.rs`). `facts.rs`
looks at the main working tree and asks git, `lines.rs` makes a line of it with
its state and its words. What is read of a repository has a limit, no link is
followed out of it, nothing of it is run and the network is not used; what cannot
be told is "not known", never "missing". It is asked for when the page is shown,
and again with the rest of the page.

- **An agent** is asked a text that is constant but for the names of a few known
  files, and for where passwords were found: what a file of the repository says is
  never repeated in it.
- **What Gypaete does itself** (`direct.rs`) is told whole before: files, commands
  and what leaves the computer. The answer carries a mark of all of it, and what
  the user agrees to is sent with that mark: when it would no longer be the same,
  nothing is done. Files of the project are changed in a new worktree, committed
  and said to be ready.
- **Looking for known faults** runs a program of the user's computer on a copy
  of the list of what the project uses, so that the project does not say what is
  run. `cargo deny` needs the project itself: it is given rules of ours in the
  place of its `deny.toml`, and is not offered where the project says how cargo
  runs. What was found, and when, is kept in memory until the daemon ends.
- **A version** (`release.rs`) is planned, then made of the commit that was shown
  and of no other. The files that say its number and the workflows are those of
  that commit (`committed.rs`), and not of the folder. Which workflows start for
  its name is read without a full reader of YAML (`forge.rs`): all that is not
  understood to the end, and the files of other services, are said to be
  possible. Where it goes is what `git remote get-url --push --all` answers. The
  mark that is sent back covers the commit, the name, these addresses, the
  `pre-push` hook and what starts: nothing is marked when one of them changed.
  Only the tag that is named is pushed, whatever `push.followTags` says; the hook
  of the user or of the project runs, which the page says.
- **Without the network** is held to where git would fetch by itself: in a clone
  that left some of the files out, what the page reads is not fetched
  (`GIT_NO_LAZY_FETCH`, which git has since 2.45), and is not known.
- **A name that comes from the repository** goes through `shown.rs` before it is
  put among our words: it has a longest length, nothing that cannot be seen, and
  quotes when it is not plain.
- **A file of `.gypaete/` kept on this computer only** (`own.rs`) is found by
  `Repositories::file_of`, which all that uses these files goes through. One
  that the project has comes first, even when it cannot run. What is used is
  shown on its line, and can be stopped there, also when the line was said not
  to be for this project.
- **Passwords in commits** (`scans.rs`) are two lines. The first only says
  whether `leaks.rs` looks before a merge or a push, and with what. The second has
  it look at `git log` of the commit of the main working tree, on a click and for
  five minutes at most, whether it is turned off or not. What was found is kept
  in memory with that commit until the daemon ends. The two ways that send commits
  from here, `gh repo create --push` and the tag of a version, do not look:
  `before_they_go` adds to what they say of what leaves whether that was done, up
  to that very commit. An agent is asked with the places: a commit in hexadecimal,
  a line, and the name of the file only when it is plain.

**The page of all projects**, which "All projects" opens above the repositories,
is made of the same: what waits for the user in any project, then a line for
each repository of the list, one that two computers have being there once. `ReadOverview` is asked for each repository, no
more than two at a time of one computer, since a large one takes seconds to
read; the names, the agents and what waits are known already and are drawn at
once. All are asked for when the page opens and when a computer answers again;
while it is open, only those whose worktrees changed or where an agent stopped
working, and those read more than a minute ago when the window is active again.
An answer goes to its own repository, and is dropped if that one was forgotten
meanwhile. A repository that is not where it was, or whose computer does not
answer, is not asked for, and its line says so. What is said of a project is
the first sentence of the first paragraph of its README. What an agent that
cannot go on was about to do is not on this page: it is said where it is
answered. The page is over what was shown, the page of a project included, and
goes back to it (`workspace/project/home.rs`).

**What the user has to decide** is one list, `to_decide` in
`workspace/decisions.rs`: the open questions, then what is written in the files
of the projects, without the records that a question is about. The pill, the gold
counts of the list and the blocks of both pages are all made from it. What is
written is asked with `ReadDecisions` of the daemon of every computer that has the
project, in the background and no more than two repositories of a computer at a
time: once the window has its list, when a computer answers again, when worktrees
changed, when an agent stopped working, and, when the window is active again or the
page of all projects opens, for what was read more than a minute ago. Nothing is
read on a timer nor while a frame is drawn, and a daemon that does not know the
request leaves the questions alone in the list. Each daemon is given the commits
that the main working trees of the other computers are on, and tells what it settled
since: that is not asked for the other one.

The words the user writes (`replies.rs`) are kept in `window.json` until they give
their answer. The daemon of the agent has it from then on, with the questions
(`questions/decided.rs`): it is on disk before the window is told that it is taken
in, a second one to the same decision is refused, and all windows show the same.
Once the agent is at rest, the daemon reads the decision again, and types the answer
only if it is written as the user read it. The line that is typed is always the same;
what the files say goes with it, quoted. An agent that is started for an answer has it
in its first request, and the window tells the daemon so. An answer has come back
when its agent is no longer at work on it, from how the session is now and not from a
change that somebody saw: gone, or at rest since it began, or at rest for a minute
without having begun, which is looked at when something happens there. An agent with a
task in the background is at work still. The decision is in the list again once the
repository of that agent was read after that, if it is still there: no other computer
is waited for, nor that one for more than ten seconds, by a timer that runs once for
each reading. What is being read is not asked for again until it is there. A question
of an agent about a record is followed in the same way.

The edge of the list is dragged to give it another width. Two clicks there,
or on the marble under its last line, make it as wide as what is written in
it, and two more give it back its standard width, which follows that of the
window. A click on the eye above the list folds it, and so does dragging its
edge near the side of the window: each repository then has its name written
from bottom to top, in the middle of the marks of its working trees, and what
they are called under the pointer. The main one is a square, and its
worktrees are smaller ones under it, two on a line. The repository of the
place that is shown has them all, up to two thirds of the height of the list.
The others have four lines of them at most, and fewer when there is not room
for that, down to one; the list scrolls when that is still too much. Of the worktrees there
is no room for, the last cell says how many they are, and a click on it
unfolds the list: the one that is shown and those where the user is waited for are
always there, then come those that are ready or whose turn is over, that work, and the others. A click on the eye again, or dragging the
edge back, unfolds it. Under a list that is too narrow for its words,
"Settings" is the first to have only its sign, then "Add a repository" is
cut. The width is kept in the file `list` of the data
directory, for the next window. GPUI writes from left to right only: the
names of a folded list are drawn from the outlines of the font of titles,
and one that font cannot write has its first two letters.

Under the pointer that eye looks harder: its globe grows, and its lids and
its pupil narrow. It goes back to rest more slowly, and blinks when it is
clicked on. At rest it is the drawing the notification area has, and the
window draws the same shapes itself only while it moves. Each of those frames
asks for the next one, at the pace of the display and for less than half a
second, and none is asked for once the eye is still. Without animations it
does nothing. The closed eye, when there is no daemon, does nothing either.

The mark of an agent at work is that eye in one color, whose lids go half
way round it, rest, and go on. It is in the list and on its tab, on the tab
of a session that starts, and large in the place of the terminal when a
worktree takes more than 0.4 s to be made. It is drawn twenty times a second
while such a mark is on the screen, each step asking for the next one, and
nothing wakes up otherwise. It stands still when animations are off. What it costs is in
[performance.md](performance.md#an-agent-at-work).

On the page of a project, a light goes round the card of each topic an agent is
at work on, in six seconds (`workspace/project/light.rs`). It is drawn at the
steps of that mark, which is on the same card, so it wakes nothing up by itself
and ends with it: when the page or the window is not shown, or when animations
are off, where the border of the card is in one color. It is the border drawn
again in short pieces, more or less lit, each a quad and not a path. What it
costs is in [performance.md](performance.md#the-cards-of-topics-at-work).

When a worktree is merged or removed from the window, its line falls to the
bottom of the list and breaks into small bones, and a bearded vulture, the
bird Gypaete is named after, comes to eat the few that stay, then leaves.
It is only a drawing. It starts once the daemon has said that the worktree is
gone and the line has left the list, so nothing waits for it and a refusal
shows none of it; a click goes to what is under it. Several worktrees removed
in a row fall in the same scene: each one breaks into other pieces, and the
bones it leaves lie beside those still there, never on one, where there is
room. It ends when the list is folded or unfolded,
and there is none when animations are off, nor where the list has less than 48 pixels of height. What is
seen is computed from the time alone (`crates/gypaete-desktop/src/feast.rs`),
without any UI type, and the window is drawn again as it is for an agent at
work, until the bird has left. What it costs is in
[performance.md](performance.md#a-line-that-falls).

The name of the window is a drawing, in the capitals of the font of titles
with an A that has no bar. It goes away where the list is too narrow for it,
rather than being cut.

Ctrl+Tab and Ctrl+Shift+Tab go through the tabs of the place that is shown,
and Ctrl+Shift+PageDown and Ctrl+Shift+PageUp through the places of the
list.

What ends or removes something has no button, only an entry in the menu of
a right click: a button is one stray click away. The end of a worktree that
is ready, merged or gone is the exception: nothing is lost there, and it
asks.

The list follows the daemon: clients that subscribed are told when the
daemon adds or forgets a repository, makes or removes a worktree, or
renames a branch, and ask for the list again. What is done with git itself,
behind the daemon, is not told: such a worktree enters the list the next
time the list is asked for, which a session started there causes, and a
branch that was renamed or checked out by hand is shown under its old name
until then.

## Git and GitHub

`gypaete-git` wraps the `git` command-line program behind an internal trait,
and GitHub operations go through the `gh` program behind a second trait.
([ADR-0009](adr/0009-git-and-github-through-clis-behind-traits.md))

**Exists today:** the trait and its implementation for what worktrees need:
listing them, telling whether a name can be a branch and whether a branch
exists, adding and removing a worktree, telling whether one holds work that
is not committed, counting the commits one has and another lacks, finding
their common ancestor, telling which files changed and the lines of one of
them, committing named files as they are on the disk, listing the branches with
their last commit, counting the commits of each day, and repairing worktrees
after a move, and what is around the branches: the remotes, what is ignored,
the tags, making one and sending it. Git 2.38 or later is required, and
checked the first time git is needed: a machine without git still gets
sessions, and whoever asks for a repository is told what is missing. Git is
run without a terminal to ask anything on, and what it says when it refuses
is passed on to the user.

**Exists today**, tried with a stand-in for `gh` alone but for reading: the
second trait, `Forge`, and its implementation with `gh`. A repository can have
its worktrees merged by pull request
([ADR-0065](adr/0065-a-repository-can-have-its-worktrees-merged-by-pull-request.md)):
`SetPullRequests` turns it on once GitHub was asked about the repository, and
refuses, with what to do, where it cannot be merged from here.
`PullRequestRequest` is what goes on with the pull request of one worktree: what
opening it would send and who could read it, opening it, its checks, the end of
the log of one that failed, what people say, and having the agent of the
worktree told of either. `MergeWorktree` then has GitHub merge, brings the main
working tree forward to what GitHub has, and removes the worktree.

- GitHub is asked with the remotes, for the worktrees that are ready or have a
  pull request, when a client asks, and after what the daemon did there itself.
  Nothing asks without a client. The last answer is kept in memory and goes with
  the listing of the worktrees, which asks nobody. Questions are numbered: a late
  answer does not replace that of a later question.
- When all the checks of a commit are over and some failed, the daemon tells the
  agent by itself, once for each commit and three times at most for a pull
  request (`followed.rs`). Once the agent says that it is ready again, and its
  review ended well, the daemon pushes its commits. Both are only done for a pull
  request that was opened from Gypaete, and which one that is, with the commits
  that were told of, is on disk: a daemon that is replaced does not start
  counting again.
- Before GitHub is asked to merge, the daemon looks for what would keep the main
  working tree from following: commits of its own that GitHub does not have, or
  another branch. The commit the user agreed to goes with the request, which
  GitHub refuses when the branch has moved.
- A pull request is that of a worktree when it is open in the same repository
  for a branch of that name, or when it has the commit of the worktree or the
  one that was pushed. So neither a fork with a branch of the same name nor a
  name that was used before is taken for it.
- `gh` is run in the main working tree, without a terminal to ask anything on,
  and ended after a minute. When it is missing, not signed in, or finds no
  repository of GitHub among the remotes, the message says so and what to do.
  Gypaete reads no token.
- What the agent is told waits until it is at rest, in memory only: a daemon
  that is replaced meanwhile forgets it. A failure is told again with the next
  fetch. The log and the comments are pasted apart from what is asked of it,
  which is typed: they are the text of a program or of somebody else, who is said
  to have rights on the repository or not to be known to.
- A branch that is pushed to a fork cannot be opened: `gh` is told the name of
  the branch alone. A repository that only allows squashing or rebasing cannot
  choose it. The branch that was pushed stays on GitHub after the merge.
- In the window, `pull_request.rs` says what comes in the place of "Merge" and
  what the line says, `workspace/pulls.rs` does it, and
  `workspace/review/view/pull.rs` draws the page, a third face of the side panel.
  What people say is read when that page is opened or refreshed, and only then.
  An address that a check gives is only opened when it is one of `https`.

One thing of GitHub does not go through that trait: making a private repository
from the [setup of a project](#in-the-window), which runs `gh` by itself.

Using the user's own `git` is the most reliable way to get worktrees right and
to respect the user's configuration, hooks, credential helpers and commit
signing. It also works with whatever repository format the user's git
supports: this very repository uses SHA-256 object names, which libgit2 cannot
read. Output is read from git's stable machine-readable formats. Changes in
a worktree are to be detected through filesystem notifications, not by running
`git status` on a timer; nothing watches a worktree yet.

The traits are there so that a faster read path (for example a pure-Rust git
library) or another forge can be added later without touching callers.

## Storage

Planned: the daemon keeps durable state in one SQLite database: sessions
(agent kind, working directory, the agent's own session identifier for
resume, status history), paired devices. One file,
no server, transactional, easy to back up and to inspect.

**Today** there is no database. The running hosts are the sessions that run,
git is the list of worktrees, and three small JSON files in the data
directory hold the list of repositories, the choice of agents and what it
takes to start each session again
(see [Files that outlast a daemon](#files-that-outlast-a-daemon)). Those
files move into the database when there is one.
([ADR-0018](adr/0018-git-is-the-record-of-worktrees.md),
[ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md) and
[ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md))

User configuration lives in text files, so it can be versioned and managed
declaratively, which matters on NixOS.

Terminal contents live in memory, bounded by a scrollback limit of 10 000
lines. They are written to the data directory when a host ends on request,
and only then: a host that is killed outright, or a machine that loses its
power, leaves what the stop before wrote, or nothing.

### Topics

**Exists today.**

The topics of a project
([ADR-0066](adr/0066-each-topic-of-a-project-is-a-small-file-of-its-repository.md))
are files of its repository, `.gypaete/topics/<name>.md`, and the
daemon keeps nothing of them. `gypaete-topics` reads one whatever is in it, with
a list of what is to be corrected and where, and changes only the line it is
asked to change. A file over 64 KB, one that is not UTF-8 and a symbolic link
are not read. `gypaete topic` runs it on the working tree it is typed in, which
it finds with git, and neither asks nor starts the daemon.

For the page of a project, the daemon hands over the files as they are, with
`ReadOverview`: those of the main working tree, and of each branch what it changed
of those it works on or that main does not have, read from its worktree or from its last commit. At most 200 files and 1 MiB
are told, and 256 KiB read of what a branch changed, 8 MiB for all branches, its
own topic first. The page says how many were left out. A topic that others need counts as there
once *main* says it is in trial or shipped, and one that has no file is taken as
there. The hook that starts an agent tells it of the topics where the working tree
has some, and says nothing elsewhere.

What the owner has to decide on a topic is a line of its header, which can be
there several times:

```markdown
- Decide: [Do lights go out at midnight?](../../docs/adr/0012-lights.md)
  Changes: The empty berths are dark.
  Recommended: Accept.
  If refused: They stay lit.
```

The link, to a document of the repository, and the three lines under it can be left
out. `gypaete topic decide` adds one and takes it out, and `check` says what is
wrong with it, a document that is not there included. For `ReadDecisions` the daemon
reads these lines, and the records of `docs/adr` that are proposed, as `Status:
Proposed` in their header or their front matter, or under a `Status` title, in the
main working tree and in the worktrees, as it reads topics: at
most the last 1000 records of a working tree, 16 KiB of each and two seconds in all,
links not followed. A
record that a topic names is told with it, once. A line or a record is settled when
the main working tree or a branch had it where they parted, which git tells, and has
it no more. No more than 20 lines of a topic and 100 decisions of a repository are
told, with 256 KiB of text. The reply says how many files and lines it left out, and
the page says so. Characters that do not show are taken out. Only the document of a
decision that waits can be read by `ReadDecisionDocument`; it has to be there, in that
repository, and nothing under a `.git` is one.

What the owner has to try of a topic in trial is under a heading of its file, one
more for each:

```markdown
## To try

### Put the lamps out

- Open: The register, at the berth 12.
- Do: Turn the key.
- Expect: The berth is dark, and the quay stays lit.
```

`gypaete topic try` writes one and takes it out. The daemon knows nothing of it: the
window reads it in the files it is handed for the page, and keeps what the user found
(`tried.rs`) by the text of each, so that another text is to be tried again. It is given
as the answer to a decision that no file asks, all of a topic at once: the daemon holds
it until the agent is at rest. What was found wrong is let go once an agent has it, and
what works once no version of the file has it any more.

## Security model

- **Local clients.** The local sockets are in a directory that Gypaete creates
  for its owner only (**exists today**). Any process running as the same user
  can control the daemon, which is the same trust level as that user's shell.
  A program in a session can copy to the clipboard of the clients attached to
  it; nothing lets it read a clipboard.
- **What is kept of a session** (**exists today**) is in the data directory,
  in files that only their owner can read: the command of each session, and
  what its terminal showed when it was stopped. A secret that was printed
  in a terminal is in that file until the session is closed.
- **What is about to leave the computer** (**exists today**) is looked at before a
  merge or a push made from the window, as said [above](#worktrees). It is a help
  against a mistake, not a barrier: the user goes past it with a click, git alone
  does not know of it, and an agent that runs `git push` is not looked at. Nor is what
  opening a pull request sends, or a correction the daemon pushes to one by itself.
- **The other computers of the user** (**exists today**).
  A computer is let in by its key alone, and only once the user compared the
  same six digits on both and said yes on both
  ([ADR-0051](adr/0051-two-computers-are-paired-by-a-code-shown-on-both.md)).
  A paired computer can do what a client of this one can, its terminals
  included. Git, which it fetches with, is given the checked out branch of the
  main working trees of the repositories the daemon knows, and can write
  nothing here. The key of this computer and the list of the others are files of
  the data directory, which the link refuses to use when other users could
  read the key or change the list. Forgetting a computer closes its
  connections at once. With accepting turned off a computer lets nobody in,
  announces nothing, and still reaches the others. No key and no secret is
  written in a log; a test checks it. Through a relay, an unknown key gets no
  answer. By a direct address it is refused just after the handshake of QUIC,
  and iroh has most often sent it the other addresses of this computer by then.
  Accepted for now
  ([ADR-0069](adr/0069-one-relay-at-a-time-and-what-a-refused-stranger-can-see.md)),
  and said in the guide. A relay sees the addresses and the public keys of
  the two computers, when they are connected and how much passes, and
  nothing of what is said. None is contacted unless the user said yes.
- **Remote access is off by default** and enabled explicitly.
- **Identity is a key, not an account.** The daemon and each device have a key
  pair. Connections are authenticated by key and encrypted end to end. When a
  direct connection cannot be established, relay servers forward the encrypted
  traffic without being able to read it. No Gypaete-operated service is
  involved.
- **Pairing a phone** (**exists today**). The computer shows a QR code that
  contains its public key, its addresses, its relay if it uses one, and a secret
  that serves once and lasts two minutes. The phone scans it, connects, and
  presents the secret. Both show six digits, and the user says on the computer
  that they are the same. Later connections are authorized by the key of the
  phone alone. While the code is shown, an unknown key that comes through the
  relay is heard for a pairing, with the secret only. Phones are listed and
  forgotten as computers are
  ([ADR-0070](adr/0070-a-phone-runs-the-link-in-its-application-and-is-paired-by-a-code-it-reads.md)).
- **What a paired device can do.** It can type into terminals, so it is
  equivalent to shell access as the user on that machine. A pairing code must
  be treated like a private SSH key until it expires.
- **Agent permissions are not bypassed.** Gypaete relays an agent's permission
  prompt; it does not auto-approve in v1.
- **Push notifications**, after v1, will go through a third-party push service
  and therefore a relay. Their design, including what content may leave the
  machine, is deferred to that milestone.

## Crate layout

| Crate | Role | Status |
|---|---|---|
| `gypaete-term` | Terminal core: pseudo-terminal (`portable-pty`) and emulation (`alacritty_terminal`). No UI dependency. | Exists today |
| `gypaete-proto` | Wire protocol: messages, framing, handshake, frames of a screen, and where a daemon keeps its files. | Exists today |
| `gypaete-host` | The session host, as a library. | Exists today |
| `gypaete-daemon` | The daemon, as a library. | Exists today (session registry, repositories and worktrees) |
| `gypaete-client` | Shared client core: connection, protocol, state sync. The phone uses it through `gypaete-phone`. | Exists today |
| `gypaete-phone` | What the application for the phone is built on: the link and the client core behind a few calls, exported to Kotlin through UniFFI. | Exists today, for Android |
| `gypaete-cli` | Binary `gypaete`: the command-line client, `gypaete daemon`, `gypaete host`, `gypaete hook`, `gypaete after-setup` and `gypaete with-environment`. | Exists today |
| `gypaete-desktop` | GPUI application, binary `gypaete-desktop`. | Exists today |
| `gypaete-marble` | The marble of the desktop application, as pixels. No UI dependency. | Exists today |
| `gypaete-eye` | The eye that the window and the icon show: its shape, and how it blinks. No dependency. | Exists today |
| `gypaete-tray` | Binary `gypaete-tray`: the icon of the notification area, with its drawings. | Exists today, on Linux |
| `gypaete-link` | Binary `gypaete-link`: the link to the other computers of the user, over iroh, their pairing, and the `git upload-pack` they fetch from. The only crate with iroh and tokio. | Exists today, on Linux |
| `gypaete-voice` | Binary `gypaete-voice`: writes what is said, with the list of the models it can download. The only crate with an engine that recognizes speech. | Exists today, on Linux |
| `gypaete-agents` | Agent adapters: how to start an agent so that it reports its status, and what its reports mean. | Exists today, for Claude Code |
| `gypaete-topics` | The topics of a project: the format of their files, what each lacks, and where the graph has them. No dependency on the daemon, on git or on a UI. | Exists today |
| `gypaete-git` | Git and GitHub layer: the `git` program behind a trait, and `gh` behind another. | Exists today |

Dependency direction: UI crates depend on `gypaete-client`; `gypaete-client`
and `gypaete-daemon` depend on `gypaete-proto`; nothing below the UI depends on
GPUI. The daemon and the host are libraries so that tests can run them inside
the test process. A crate is created when it has code to hold, not before.

## Performance principles

The project's priority after stability is responsiveness: low input latency,
smooth rendering, small memory and CPU footprint. These principles are how that
is meant to be achieved. The measurements and the budgets are in
[performance.md](performance.md).

- **Event-driven, no polling.** Terminal output, hooks, filesystem changes and
  network messages arrive as events. Nothing wakes up on a timer to check
  whether something changed, but for what git remotes have, every five minutes
  while a window is open: they tell nobody
  ([ADR-0035](adr/0035-the-daemon-talks-to-remotes.md)). An idle
  Gypaete should consume no CPU.
- **Draw only on change.** The UI renders a frame when something visible
  changed, not continuously.
- **State in the daemon, a thin UI.** The UI holds what it displays, so its
  memory stays proportional to what is on screen.
- **Bounded memory.** Scrollback and buffers have explicit limits.
- **Measure, then budget.** Milestone 0 measured input latency, frame cost,
  idle CPU and memory on the prototype and wrote budgets down. Later
  milestones defend them with the same measurements. A budget is never set
  before the thing has been measured.

## Testing strategy

- **Terminal core, exists today:** unit tests on the emulator and on key
  encoding, and tests that spawn a real program in a pseudo-terminal and
  assert on the resulting grid. No window is involved, so they run anywhere,
  including in the Nix build sandbox and in CI.
- **Protocol, host, daemon and client library, exist today:** each crate is
  tested through its public interface, with real programs in real
  pseudo-terminals. The daemon's tests start a daemon inside the test process
  and speak the protocol to it; they stop it and start another one to check
  that sessions come back with the same screen.
- **Command line, exists today:** end-to-end tests that run the real `gypaete`
  program: a daemon and hosts as separate processes, the daemon killed
  outright, the daemon and a host told to terminate as a machine that shuts
  down tells them, sessions stopped and started again, and `gypaete attach`
  running in a pseudo-terminal whose screen the test reads.
- **Desktop window, exists today:** tests that run real programs in a real
  GPUI window rendered off screen, on a daemon started inside the test
  process. They press keys, click on the parts of the window where the
  window says it drew them, and check both the grid and the pixels of the
  rendered image. They need a graphics adapter and fonts: plain `cargo test`
  skips them, `cargo test -- --ignored` runs them on the graphics card of the
  machine, and `nix flake check` runs them in its build sandbox, on the
  software Vulkan renderer of Mesa (lavapipe) and fonts the flake gives.
- **Two versions together, exists today:** the programs of an earlier version
  and those of the checkout, each on either side: a client and a daemon, a
  session host and the daemon that takes over, the data directory, two links
  that pair on the loopback interface. `scripts/compatibility` builds the
  earlier ones and compares the schemas of the protocols, more strictly than
  their format asks: a request that was given another number, its own one
  reserved, is a failure, and each run first checks that it is. It is run before a
  version is made, and not by `nix flake check`, which cannot read the history
  of the repository. The window of one version with the daemon of another is
  not tried, only what it asks.
- **Icon of the notification area, exists today:** tests that run the real
  `gypaete-tray` on a session bus the test starts for itself with
  `dbus-daemon`, in front of a stand-in for the notification area, with a
  daemon inside the test process and scripts in the place of the window and
  of `gypaete`. They read the icon and its menu from the bus as a panel
  does, and click. Another stand-in takes the notifications, and is clicked
  on. No panel of a desktop is involved, so they run in the
  build sandbox and in CI.
- **Agents, exists today:** the adapter of an agent is tested on what the
  real agent was seen to send. End to end, a fake agent stands in for it: a
  small script named `claude` that runs the hooks it is given the way Claude
  Code does, so the tests need neither a real agent, nor a subscription, nor
  the network. Whether the real agent still behaves as recorded is checked by
  hand, with the real agent.
- **Git and worktrees, exist today:** the tests run the real `git` on
  repositories they create in a temporary directory, with the configuration
  of whoever runs them left out. The end-to-end tests of the command line
  create a worktree, run a real setup script in the terminal of a session
  and read its screen.
- **UI:** kept thin so that little logic is only testable through a window.

Tests wait for what they expect to appear, with a deadline, rather than for a
fixed time. That is the one place where the code base polls: a test has
nothing to be woken by.

## Known gaps

What milestone 1 leaves out, short of what a terminal user would expect:

- `gypaete attach` cannot scroll the history of a session, and the wheel there
  does whatever the outer terminal does with it. The desktop application
  scrolls.
- The place of a client in the history of a session lasts as long as it is
  attached: it starts at the bottom again after the daemon was replaced.
  When the screen is resized while several clients are scrolled back to
  different places, only the nearest to the bottom is sure to stay on its
  lines. A session whose host was started before 2026-12-23 keeps one
  place for all its clients until it ends
  ([ADR-0021](adr/0021-each-client-has-its-own-place-in-the-history.md)).
- `gypaete attach` cuts a session that is used from a larger window, on the
  right and at the bottom, until one types in it.
- In a session of another computer, a program that records opens the
  microphone of that computer, and not of the one where the window is: the
  dictation of Claude Code does. The window is to dictate by itself, which is
  not built
  ([ADR-0069](adr/0069-gypaete-writes-what-is-said-to-the-window.md)). The same
  goes for a program that reads the clipboard by itself, as Claude Code does
  for a picture. Text that is pasted comes from the computer of the window; a
  file that is dropped on a terminal does nothing, on any computer.
- A program that asked its terminal for its colors is told when the theme
  changes if it turned mode 2031 on, as Claude Code does. Another keeps
  those it chose for a dark background on a light one until it is started
  again. A session whose host was started
  before the themes existed stays dark in a light window until it is
  stopped and started again
  ([ADR-0026](adr/0026-each-client-says-the-colors-of-its-terminals.md)).
- A selection of text, in the desktop application, is lost when the program
  writes over it, when the history forgets its first line, when the size of
  the terminal changes and when a program takes or leaves the alternate
  screen. A program on the alternate screen has no history to select in, and
  what it scrolls by itself is not followed. There is no rectangular
  selection, and no search
  ([ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md)).
  In a session whose host was started before 2026-12-24, or behind a daemon
  of before, a selection holds no more than the screen shows and is lost when
  it scrolls, as [ADR-0020](adr/0020-text-is-selected-by-each-client.md) has
  it. `gypaete attach` has no selection of its own.
- What is ready to be merged is asked of git when the worktrees are listed.
  The window asks again when the daemon changed something and when an agent
  ends its turn: a commit or a merge made in a terminal shows at the next of
  those. The merge checks it again.
- Worktrees that conflict are not merged in one go: those left out of a set go
  next, once their agents took the main branch in, for two rounds at most
  ([ADR-0056](adr/0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md)).
  Only Claude Code resolves there, repairs what fails in the folder apart, and
  writes the script that runs the tests.
- The button "Merge 2 together" is not in the folded list.
- An agent without its terminal is Claude Code only, and was tried on one
  computer only. It has no tool to publish artifacts, which the same Claude Code
  2.1.358 has in its terminal in the same folder; the connectors of claude.ai are
  there. Files are not dropped on its page, and what is written in its
  box is lost when it goes on in its terminal. The agents that review, repair or
  are started by auto-mode always have a terminal. The
  questions that Claude Code asks with its own tool are above the box, and those
  of `gypaete ask` in the panel, as they were.
- In a folder Claude Code was never started in, it first asks whether to trust
  it, and no hook says so: auto-mode stays at the step where it foresees until
  that is answered in the tab "Foresees". "Start several" says that an agent
  looks at it until then, and can be used meanwhile.
- A session "Foresees" that "Start several" had started when the daemon was
  replaced stays open, and what it says is refused.
- Worktrees merged together were tried with the real Claude Code on a
  throwaway repository only, not by clicks in a window. The folder apart is
  built from nothing each time.
- Tests that a daemon has to run again as it starts have its environment, and
  not that of the window that asked for the merge.
- Only Claude Code can be asked to take in what was merged. Codex and the
  others are not written to: what tells that nothing is being typed there is
  only known of Claude Code. A worktree with another agent stops the line,
  and says so.
- The line of the worktrees to update is lost when the daemon restarts. The
  next merge, or "Ask its agent to update it", makes it again. A merge made
  with git, outside of Gypaete, makes none.
- An empty line of Claude Code is known by how version 2.1.347 draws it. If a
  later one draws it in another way, nothing is written to it, and the window
  says that something is typed or open in its terminal.
- A proposal of a session that was closed waits in the main working tree of
  its repository, where a window of before does not show it. One of a
  repository that is removed from Gypaete stays in `proposals.json`, unseen.
- An agent on another computer that is on the topic of a proposal cannot be given
  a message from here: the one that proposed is told to tell the user. A message of
  `--now` waits for the step at work to end, however long it is, and for the
  agents that were started by a build of before, until they are at rest. Two
  proposals for one topic made on two computers at the same moment are both
  taken in.
- Only Claude Code can be handed one: for a worktree where
  another agent works, `gypaete propose` says to tell the user.
- Only Claude Code is told of `gypaete ask`, and can be given an answer. That
  of another agent is copied by hand.
- What an agent asks in the text of its conversation, without the command, is
  under the pill. Nothing tells it from work that is finished: the line of
  its worktree says "turn over" for both, with its last words.
- An answer is given a second time when the daemon ends between writing it in
  the terminal and taking note of it.
- An agent that is typed in a terminal is not known as one: the program of the
  session is the shell. Nothing says then that it shares its folder with
  another agent, nor of one that was started outside of Gypaete. "Dismiss" is
  only known by the window it was clicked in, until it closes.
- Agents other than Claude Code and Codex are not told of `gypaete propose`,
  and cannot be started with a first message by it.
- Whether what an agent said last was read is only known by the window that
  showed it, until it closes.
- In the sandbox Codex 0.177.4 gives its commands by default, `git commit`
  in a worktree and `gypaete ready` both fail: git writes in the main working
  tree, and `ready` connects to the socket of the daemon. The user has to
  allow them outside of it. Seen with `codex sandbox` on 2026-12-23.
  `gypaete propose` connects to the same socket.
- A program that listens for the focus is told by the desktop application
  only. Several clients on one session each tell it about their own, and it
  hears the last one.
- The log of the daemon is only put aside when a daemon is started: nothing
  trims it while one runs.
- A session started from the desktop application gets that application's
  environment. The Nix package tells the window which directories it put
  on `LD_LIBRARY_PATH` for GPUI, and the window takes them out of what it
  gives to sessions. A window started with `cargo run` does not: its
  sessions get what cargo and the development shell put there.
- Nothing stops the daemon when its last session is closed: it stays, idle,
  until `gypaete daemon stop` or "Stop everything" in the icon of the
  notification area.
- When the daemon is replaced, a `gypaete attach` ends and has to be run
  again, and what the hook of an agent reports while no daemon runs is
  lost: the status of that session is right again at its next report.
- A daemon built before 2026-12-23 does not know how to stop: its process
  has to be ended, once. The window and the command line say so, with its
  number.
- Two installations that share a runtime directory, such as a development
  build and a released one, each find the daemon of the other to be another
  build. Nothing gives them separate directories.
- What a daemon replaced is not written anywhere: a daemon that starts
  after the one before was stopped, ended or lost replaced nothing, and a
  window of an older build then offers to restart it. A window built before
  the daemon told what it replaced always offers it.
- A session whose host is another build than the daemon keeps that host
  until it ends. The list says so; nothing starts the session again in a
  host of the build that is installed.
- Replacing the daemon was tried in the tests, with daemons that run inside
  the test and with real processes, and by hand with `gypaete daemon
  restart` between two copies of the program. A real window restarting a
  real daemon was not tried, nor a real window whose build was replaced:
  the tests of the window draw both with a daemon inside the test.

What the icon of the notification area leaves out so far:

- The owner saw it once in the panel of COSMIC 1.12.0, on 2026-12-23, as it
  was first built. The eye was drawn larger and a click opens the menu
  since then, and neither change was seen in a panel yet. Its tests and a
  trial by hand read it from a session bus of their own, as a panel does;
  what the panel of COSMIC does with it is known from the sources of that
  panel otherwise.
- Nothing starts it with the desktop session: it appears with the first
  window. On a desktop without a notification area it shows nothing.
- What happens on another computer is told by the icon of each computer that
  is on, the one the user sits at or not.
- It does not say in its menu which computers do not answer: the window does.
- Whether a window takes the focus on COSMIC, when the icon opens it or
  leads it to a session, was not seen. The sources of COSMIC 1.12.0 say that
  it does.
- Its notifications were tried by hand with the server of COSMIC 1.12.0, on
  a session bus and a screen of their own, and not seen on the desktop of a
  user. No other server was tried.
- What is said of worktrees that are merged together comes from the window:
  nothing notifies of it while none is open.
- An icon that crashes leaves its notifications behind: a click on them does
  nothing, and the next icon does not tell what happened in between.
- "Hide Gypaete" closes the window. A window that is minimized counts as open. With several windows it
  closes them all, and "Open Gypaete" brings back one.
- "Restart Gypaete" restarts the build the icon is, unless another one is
  where the icon was started from: a program built again in place, or
  behind a link that was moved, as `scripts/gypaete-dev` keeps one. An icon
  started from a path of the Nix store stays that build until a window of
  another build is opened.
- A window that opens again by itself shows the same session, but not what
  it had scrolled back to nor what was selected. A real window doing so was
  not tried: the tests of the window check that it asks for the next one.
- A window built before 2026-12-23 does not close when everything is
  stopped: hung up on, it starts a daemon again. A daemon built before then
  does not know the request: the icon says so in its menu.
- The hosts of the sessions are not restarted, as before.
- When everything is stopped, the daemon waits for every host to be gone.
  If the host of one session does not end, the daemon stays and starts no
  session until it is replaced, by `gypaete daemon restart`. Nothing ends
  that host by force.
- Two installations that share a runtime directory take the icon from each
  other, each time a window of one is opened.

What sessions that come back leave out so far
([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)):

- A restart of the machine was not tried, nor a logout. The tests and a
  trial by hand, on 2026-12-23, did what one does to the processes: the
  daemon and the hosts were told to terminate, the runtime directory was
  taken away, and the sessions were then listed and started again.
- A conversation of the real Claude Code was not taken up again through
  Gypaete: the tests use a stand-in that reports an identifier as Claude
  Code does. That `claude --resume` takes that identifier was read in its
  help, version 2.1.347.
- The window was tried in its tests, drawn off screen: a stopped session
  started by a click and by Enter. A real window on a desktop was not.
- Only a host that ends on request keeps its terminal. One that is killed
  outright, or that crashes, leaves what an earlier stop wrote, which can
  be older than what the session last showed, or nothing.
- A host started by a build from before 2026-12-23 keeps nothing, and its
  session is only known to a daemon of a later build that found it
  running: it comes back in the list, with an empty terminal.
- What ran inside a shell does not come back, nor the variables of the
  shell. An agent that was typed by hand in a shell session is such a
  program: only a session started as an agent goes on with its
  conversation.
- What a full-screen program showed on the alternate screen is not kept,
  nor the modes a program had set, the place of the cursor, or where a
  client had scrolled to.
- A session whose directory is gone cannot be started again: it says why,
  stays stopped, and is closed by hand.
- A stopped session is started by the first client that asks, with the
  environment of that client. Nothing starts several at once, and nothing
  starts one when the daemon does.
- The options Claude Code is started again with are a list in its adapter:
  one that is not in it is left out, and so is a first request.
- A window, an icon or a command line built before 2026-12-23 does not know
  that a session can be stopped: it lists it as one that runs, and is
  refused when it attaches to it.

What the status of agents leaves out so far:

- An agent typed by hand in a shell session reports nothing: only a session
  started as an agent has hooks.
- A session shows *waiting* from a request for a permission until the tool
  that needed it has finished, not until the permission is given.
- From its window, the desktop application starts an agent of its list
  without arguments. One that is to be told what to do, or that is not in
  the list, is started as a task, by the branch of a worktree or of the
  main working tree, or with `gypaete new`.
- A notification that was answered or is out of date is withdrawn by the
  icon only: one that a window sent, when there is no icon, stays.
- Only Claude Code and Codex report. OpenCode and Mistral Vibe are in the
  list of agents and are started as programs: nothing is known of what they
  do, and neither was tried in a session.
- Codex was only tried against a stand-in for its model, and shows no status
  before its first request. If a later version computes the trust in a hook
  in another way, it asks to review the hooks of Gypaete when it starts, and
  shows no status until they are trusted
  ([ADR-0027](adr/0027-codex-is-given-its-hooks-and-their-trust-at-launch.md)).
- An agent is taken for installed by the name of its program alone, and
  the agents are chosen in the window only: the command line has nothing
  for them.

What the tabs of the window leave out so far:

- A session has no line of its own in the list. A tab that waits in a place
  that is not shown is told by the line of its place and by a notification.
- A tab is not given a name from the window: it is called by the title its
  program set, or by its program. A page of several is called by the
  terminal that has the keys there.
- No key gives a terminal more room, nor takes one off its page but the menu
  of its bar. The order of the tabs is kept by the window alone: another
  window, of another computer, has its own.
- The shell of the user, Claude Code and Codex take their tab along when they
  are left. The tab of another program stays, that of OpenCode and of Mistral
  Vibe among them. Zsh told to hang up ends with the
  exit code 1, as `exit 1` does: its session is closed then, where that of
  bash is kept.
- A worktree keeps the name of the directory it was made with when its
  branch is renamed. Nothing removes a worktree whose tabs were all closed.
- Whether a branch is merged is only said when its worktree is about to be
  removed, and only of the local branch that the main working tree has
  checked out: a branch merged on a server is not merged here until that is
  pulled. Commits are compared, not what they change: a branch that was
  squashed or rebased when it was merged is said to have commits that the
  other does not have.
- The branch of a main working tree is not renamed from the window, and no
  branch from the command line.

What the changes of a worktree leave out so far
([ADR-0032](adr/0032-the-changes-of-a-worktree-are-read-in-its-place.md)):

- The code has no colors of its language, and the words that changed inside
  a line are not marked. Only three lines are shown around a change: the
  rest of the file is not there to unfold.
- Nothing of it can be selected or copied, nor searched, and the page has no
  bar that tells how far it goes.
- What is edited by hand, in a terminal or in an editor, shows at the next
  turn of an agent or at the next "Refresh". A session of an agent that
  reports nothing ends no turn for Gypaete.
- The lines of a file whose name is not Unicode are not shown, nor those of
  a file larger than what is said above. A picture is only said to have
  changed.
- The commits of a worktree are not listed, nor shown one by one.
- Comments are only sent to Claude Code. Codex, OpenCode and Mistral Vibe
  cannot be: what their terminals make of such a message was not tried.
- What was typed in the prompt of the agent and not sent goes with the
  comments. A menu that is open there, or its vim mode, is not known to
  Gypaete: the message can end up there, and the window then says that the
  agent has not started.
- A comment is on lines: not on a whole file, nor on a binary one. More than
  60 lines are not all quoted. The agent does not answer a comment in its
  place, and what was sent is not kept in the window.
- The command line shows no changes: `git diff` does.
- They were tried in the tests of the window, drawn off screen, and not in a
  real window.

What repositories and worktrees leave out so far:

- A branch with commits on both sides is brought together with its remote in a
  terminal. The command line neither pushes nor fetches: `git` does. This was
  tried in tests, with a remote that is a directory, and not with one that is
  reached over a network.
- From the desktop application a worktree is not removed by force: the
  command line does it. The folder dialog is that of the desktop portal:
  without one, a repository is added from the command line.
- In the prompt for a task, text composed by an input method is not taken.
  Its command is split into words by a few rules of a shell and not by a
  shell: quotes and backslashes, but no variable, no `~` and no pattern.
- A repository that was moved is found by the user, not looked for: the
  daemon proposes no folder. Whether Claude Code finds its conversation
  again after the folder moved was not tried.
- The page of a project, and its line among all projects, show the branches, the activity and the README of one
  computer, even when another has the same repository. The pictures and the
  HTML of a README are left out, and its links to files of the repository
  lead nowhere.
- Clients are told when the daemon makes or removes a worktree, not when
  git itself is used to: nothing watches a repository, nor what changes
  inside a worktree.
- The environment of a project is only followed by Claude Code: Codex has that
  of when its tab was started.
- The teardown script is only run for a worktree that Gypaete removes: what
  is kept elsewhere for one that was removed with git stays. Nothing shows
  what worktrees take on the disk.
- A setup script that failed is not run again: the worktree has to be removed
  and asked for again.
- A session that could not be started leaves behind the worktree that was
  created for it.
- A session is placed where it was started. A shell that moves to another
  worktree is not followed.
- A removal waits for no session that is asked for after it looked at what
  runs. One that is asked for the branch of the worktree creates the
  worktree again. One that is only given a directory of the worktree, in the
  moment git removes it, is refused if the directory is gone, or else runs
  in a directory that is.
- Where worktrees are created is not a setting, beyond the data directory.
- Two daemons can share a data directory and its list of repositories, but
  each only knows its own sessions: one does not see that a session of the
  other runs in a worktree it is asked to remove.
- What is used of the subscription is only known for Claude Code. Codex
  writes its limits in the files of its sessions
  (`~/.codex/sessions/.../rollout-*.jsonl`, events `token_count`), in a
  format it does not document, and gives them to no hook nor to a command of
  its own: Gypaete does not read them yet
  ([ADR-0048](adr/0048-the-limits-of-an-account-come-from-the-status-line-of-its-agent.md)).
- What the daemon knows of those limits is lost when it is replaced, until
  the next answer of an agent. A status line of the user set up while Claude
  Code runs is shown from its next start on; one that relies on a shell other
  than `sh` has to say so. Without one, Claude Code keeps an empty line at the
  bottom of its screen for the status line of Gypaete. A limit is shown as
  full once its time has come, even if the account was used elsewhere since.

## Platforms

Linux and NixOS first, then macOS, then native Windows. GPUI on Linux needs a
graphics driver with a compatible Vulkan or OpenGL adapter and loads some
libraries at run time; the flake is responsible for providing them, both in the
development shell and in the packaged application.

What has been exercised so far is NixOS under Wayland, with a Vulkan adapter.
The X11 backend is compiled in but has not been tried, and nothing has been
built on another operating system.

Platform-specific code (pseudo-terminal details, local socket, service
integration) is kept behind small modules so that the ports of milestone 7 do
not require restructuring.
