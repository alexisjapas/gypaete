# Ideas for later

What is written here is not planned. It is not on the [roadmap](roadmap.md),
it has no milestone, and the [architecture](architecture.md) does not make
room for it. It is kept so that an idea that was thought through is not lost,
and so that nobody builds it by mistake: an idea comes back when the owner
puts it on the roadmap, not before.

What is expected but not scheduled yet, such as an iOS client, is not an
idea in this sense: it is listed at the end of the roadmap. What is
small and already thought through is in the [backlog](backlog.md).

## Conversations between agents

Taken off the roadmap by the owner on 2026-12-23, to keep to the base of the
tool first: sessions, worktrees, status, review, remote access. It was
milestone 5, under the name of inter-agent rooms.

The scenario it answers: you discussed a design separately with two agents,
they reached different conclusions, and you want them to settle it and give
you one consolidated answer. Each agent keeps the full context of its own
conversation with you, which is the point of using existing sessions rather
than starting new ones. The stated risk is that two agents talking to each
other never stop.

How it would work was decided when it was planned, and that decision stands
as the design to start from:
[ADR-0011](adr/0011-mediated-rooms-for-inter-agent-communication.md). In
short, a room is a bounded conversation between sessions that already exist,
and the daemon is its only router:

```mermaid
sequenceDiagram
  participant U as User
  participant D as Daemon
  participant A as Agent A (rapporteur)
  participant B as Agent B
  U->>D: open room: A and B, instruction, round budget
  D->>A: instruction and reply instructions, typed into A's terminal when A is idle
  A->>D: reply, through the CLI
  D->>B: A's message, typed into B's terminal when B is idle
  B->>D: reply, through the CLI
  Note over D: one round used
  loop until both agree or the budget is used up
    D->>A: B's message
    A->>D: reply
    D->>B: A's message
    B->>D: reply
  end
  D->>A: write the summary, remaining disagreements included
  A->>D: summary
  D->>U: summary and full log
```

- The daemon types a message into the terminal of its recipient when the
  hooks of that agent report it idle, and the agent replies by running a
  command. Agents never address each other.
- One message is delivered to one participant at a time, each room has a
  budget of rounds and each turn a time limit, so the exchange is bounded
  whatever the agents write.
- The room ends when all agree or when the budget is used up. One participant
  then writes the summary, with what remains open.

What it would rest on exists since milestone 2: the status that tells when an
agent is idle. Nothing of the rooms themselves was built.

## The daemon as a service

Put aside by the owner on 2026-12-23. It was planned as a systemd user
service, installed by a home-manager module shipped in the flake.

A client that finds no daemon starts one, which then outlives it: that is
how Gypaete starts today, and it needs nothing of the system. What a service
manager would add to it:

- The daemon and its sessions would run with no desktop session open: after
  a logout, or on a machine nobody is logged in to, which is where the
  daemon of a VPS runs (milestone 4).
- Each session could be in a group of processes of its own, with its own
  limits, so that an agent that takes all the memory is ended alone.
- The daemon would be started at login and again after a crash, and its log
  would be kept by the system. Today the log is in the runtime directory,
  which is emptied when the machine restarts.

What it would not add: a session does not survive the machine being
restarted, with or without it.

What it would cost: a service manager ends every process of a service that
it stops. Each session host would need a unit of its own, or restarting the
service would end the sessions, which a daemon that is replaced never does
([ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md)). That is code
that speaks to one service manager.

If it comes back, it is as a way to install Gypaete on top of the start on
demand, not in place of it. The service managers differ from one system to
the next: launchd on macOS, tasks run at logon on Windows.
[ADR-0006](adr/0006-session-host-process.md) already turned down a design
that held to one of them. Nothing of it was built.

## Web pages in the window

Put aside by the owner on 2026-12-23, until GPUI can show a native view on
Linux.

A click on a link in a terminal, to an artifact of Claude for example, would
show the page in the window, in a tab. It is a view of one page, not a
browser: no address bar, and nothing to wander with. Links are not
clickable today: that would come with it.

What it waits for: GPUI has a primitive for this, `NativeView`, where what
another library draws shows through the window. In GPUI 0.3.0 only
the renderer of macOS composites it, and the one used on Linux ignores it.
Zed wrote on 2026-12-17 that it is "macOS-only for now, with Linux and
Windows support coming soon"
([This Month in GPUI](https://zed.dev/blog/this-month-in-gpui-2026-11)). On
2026-12-23 its repository had open pull requests for
[Windows](https://github.com/zed-industries/gpui/pull/407) and for
[the web](https://github.com/zed-industries/gpui/pull/795), and none was
found for Linux.

What would be left to do once it is there:

- Choosing a web engine that can draw into such a view under Wayland. WPE
  WebKit is the first to look at; neither it nor its packaging with Nix was
  tried. The child views of `wry` work under X11 only on Linux.
- Handing the engine the mouse, the keyboard, the clipboard and the focus,
  and text composed by an input method.
- Signing in. A private artifact needs a session on claude.ai, and Google
  [refuses its sign-in in embedded web views](https://developers.googleblog.com/en/upcoming-security-changes-to-googles-oauth-20-authorization-endpoint-in-embedded-webviews/).
  This is to be tried before anything is built.
- A tab that is not a session, which is all a tab can be today
  ([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md)).
- Links whose address is not in the text of the terminal (OSC 8): the
  screen that clients receive does not carry it.

It needs a decision record. The [product description](product.md) says that
Gypaete has no web engine, and
[ADR-0004](adr/0004-gpui-for-the-desktop-ui.md) turned one down for the
interface itself. The engine would be started with the first page, in
processes of its own, so that the window keeps its
[memory budget](performance.md) and outlives a crash of the engine.

What was turned down meanwhile: opening the page in a window of Chromium
without its bars (`chromium --app=<address>`), a separate program with a web
view, copying each frame of an engine through memory, and keeping a fork of
GPUI. Nothing of it was built.

## Bots

Put aside by the owner on 2026-12-23, the day the idea came up. The
[product description](product.md) has automations started by a schedule
among its non-goals: that would have to change first, with a decision
record.

A bot is an agent that is given the same thing to do again and again, on a
schedule. The example it came from: every Saturday, look whether GPUI can
show a native view on Linux yet, and say so if it can.

A bot would be a recipe and a schedule, not a new kind of agent: what to
look for, in which project, with which agent and which model, how often and
when. Each time it runs, it is a session like the others.

- **In the window**, a line "Bots" in the list, next to "Terminals", shows
  all of them: project, purpose, schedule, last and next run, last result.
  The `+` above the tabs of a project offers a bot too, with that project
  already filled in. It is the same bot in both places.
- **A result is short**: nothing new, or a summary with links. Only the
  second one sends a notification.
- **A run that was missed** is made up for once, however many were missed,
  and looks at everything since the last one that succeeded. A computer that
  was off for three weeks causes one run, when Gypaete is opened: nothing
  starts the daemon with the machine (see
  [The daemon as a service](#the-daemon-as-a-service)).

What has to be settled:

- **Permissions.** Nobody is there to answer. The first bots would only
  read, and be refused whatever was not allowed beforehand. A bot that reads
  the web can also meet text written to mislead it, which is one more reason
  not to let it change or push anything.
- **Cost.** A limit for each run, and never two runs of a bot at once. A
  command that is run first could tell that there is nothing to look at, and
  spare the agent.
- **Time.** The daemon would wait for the next run that is due, not wake up
  to check. That wait has to hold when the machine was suspended and when
  its clock changes.
- **A daemon that starts something by itself**, which it never does today: a
  session is given the environment of the client that asks for it, and here
  there is none.
- **Agents.** Claude Code first: it is the only one whose status is known.

Each bot would be shown as a small creature, drawn in a minimal style. It
says how the bot is: asleep between two runs, busy during one, bringing
something back when it found something. Its looks and its rarity are drawn by
chance when the bot is made, and it gains levels with the scheduled runs
that succeeded. None of that changes what the bot does, and it costs no
tokens: creatures are drawn by code and do not talk. They move only while
they are on the screen. The owner chooses their style from drawings before
any is put in the application.

Others have the schedule already: read on 2026-12-23, the documentation of
[Claude Code Desktop](https://code.claude.com/docs/en/desktop-scheduled-tasks)
describes local tasks with a model, a folder, a history and one run to catch
up, and that of [Orca](https://orca.dev/docs/cli/automations) automations
for a repository, with a command that is run first. Having it next to the
projects, and the creatures, is what Gypaete would add.

A first version would hold bots of Claude Code that only read, daily or
weekly, with the run that catches up and the notification. It was thought of
as coming after milestone 3 at the earliest. Nothing of it was built.

The owner confirmed on 2026-12-31 that bots that come back on a schedule matter
to them, for later. Their example: every week, look whether vulnerabilities
were found in what the projects depend on, and check the security of the
projects themselves. Whether that is one bot for each project or one for all of
them is not decided. It is still not planned.

## What worktrees and agents take of the machine

Asked for by the owner on 2026-12-23, for later, and again the day after as
an idea without priority. On the first day the builds of this
repository took 74 GB in `~/.cache/gypaete`, 29 GB of them for two branches
that were already merged. What a worktree leaves behind is since cleared when
Gypaete removes it, by the script of its repository
([ADR-0018](adr/0018-git-is-the-record-of-worktrees.md)). What is left to
think through:

- **The disk**: what each worktree takes, its builds included, the total, and
  what is left on the disk. Gypaete does not know where a repository keeps
  its builds: the repository has to say so, as it does to clear them. It
  could then also find what belongs to no worktree any more, and offer to
  delete it.
- **The machine**: the memory and the processor that each session takes,
  with the programs its agent started.
- **Where it is shown.** The owner came back to it on 2026-12-24: all of it,
  the disk, the processor and the memory, for each project and each worktree,
  to see at a glance which one takes too much. In the list when it is wide,
  next to each worktree, a small bar for the processor and one for the
  memory, drawn in the style of the rest. By tab is possible, and not asked
  for.
- **The graphics card**, perhaps. On a machine with several, the one that the
  worktree uses most is the one to show.

Adding up the size of a directory of builds reads every file of it, and
nothing tells when it changes: it would be done when the user looks, and not
again and again. The use of the processor can only be read at intervals. The
project has no periodic timer and does not want one: such a monitor could
only read while it is on the screen, and that needs a decision.

## The work of the sessions at a low priority

Asked for by the owner on 2026-12-25, while a game stuttered, then put aside
the same day: on their computer, the agents and their builds were already
well below the game, and what weighed was the builds of nix-daemon, which
their own configuration of NixOS now puts in a group of its own at the idle
weight (`CPUWeight=idle` on a slice of nix-daemon). It would still matter on
a desktop with nothing like system76-scheduler, where the agents run at the
priority of the game.

What was measured that day (NixOS with COSMIC, kernel 7.3.9, systemd 262, 16
threads), with a stand-in for a game, 2 threads that each need 5 ms of
processor in every frame of 16.7 ms, against 4 threads that keep the
processor busy, all on the same 2 threads, 8 seconds for each case, out of
960 frames:

| The busy threads | Middle frame | 1 in 100 | Worst | Late |
|---|---|---|---|---|
| None | 5.1 ms | 5.2 ms | 5.4 ms | 0 |
| In the same group, same priority | 15.3 ms | 25.9 ms | 29.0 ms | 92 |
| In the same group, 10 nice levels lower (close to how system76-scheduler sets them) | 6.9 ms | 12.4 ms | 12.9 ms | 0 |
| In a group of their own, weight 100 | 806 ms | 1385 ms | 1397 ms | 960 |
| The same, idle class inside | 865 ms | 1619 ms | 1636 ms | 960 |
| In a group of their own at the idle weight (two runs) | 5.8 to 6.0 ms | 6.7 to 11.1 ms | 10.4 to 27.2 ms | 0 to 2 |

What follows from it:

- **Linux shares the processor between groups first** (cgroups with the cpu
  controller), then inside each group. A group at the weight of an
  application is the worst case: the group of the game is spread over all
  the threads, and weighs little on those where the load is. The priority of
  the processes inside a group changes nothing for the others. Only the idle
  weight of the group (`cpu.idle`) gives way.
- **Lowering each process does not hold** where system76-scheduler runs: it
  set a process at the idle class back to the normal class, at nice 9,
  within the minute, and at once when that process started a program. It
  leaves alone what is started through `nice` or `chrt`. And a user cannot
  raise again a priority they lowered (`RLIMIT_NICE` was 0): a setting that
  lowers processes cannot be undone for those that run.
- **What would work**: the program of each session, not its host, started by
  `systemd-run --user --scope` in a slice of Gypaete at the top of the user's
  manager, named after the data directory so that a daemon of trials has its
  own; the pictures of a review and the script that clears a worktree there
  too. The setting is the weight of that slice, idle or 100: it applies at
  once to what runs, and can be undone. Creating a scope took 5 ms, changing
  the weight 4 ms. systemd enables the cpu controller inside that slice only,
  not in the group of the applications. Sessions started before stay where
  they are until started again; with no user's manager of systemd, and on
  macOS, it needs another way.
- **What it would cost**: code that speaks to one service manager, and a
  unit for each session in `systemctl --user`. While it is off, the sessions
  together weigh as much as all the applications, which on threads where
  their work is concentrated is more than they take in the group of the
  window today. What an agent draws of the typing is drawn by its own
  process, which waits when the applications keep the processor busy.
- **The builds of nix-daemon** are out of reach: they are not processes of
  the user. `cores` and `max-jobs` given in `NIX_CONFIG` do reach nix-daemon
  from a user it does not trust (3 cores seen, two builds one after the
  other), and `NIX_CONFIG` can `!include` a file that each command of nix
  reads, which a setting could change. That is a limit, not a priority: it
  slows the builds when nothing else runs too. The idle class of nix-daemon
  alone (`nix.daemonCPUSchedPolicy`) would not do, by the measure, since its
  group still has the weight of the system services.
- **The disk, the memory, the graphics card**: on that computer the NVMe disk
  has no scheduler, so `ionice` does nothing, and the user's manager is not
  given the control of input and output. A limit of memory (`MemoryHigh`)
  would be one more property of the same slice. The window tests and the
  pictures draw on the card the toolkit picks; the pictures could draw with
  lavapipe on the processor, as `nix flake check` does.

Holding the heavy work until the user says so was turned down: the owner
wants the work to go on and give way, however slow it gets.

## An agent that organizes the others

Put off by the owner on 2026-12-25. Their aim is many agents on many different
things, with less and less need to talk to them. One session already does part
of it by hand: they talk with it, and it writes what the others are started
with.

What it would add: a list of tasks, each with what tells that it is done and
which others it has to wait for; two tasks on the same part of the code sent one
after the other; decisions prepared, to be answered together.

What it would not do is approve everything. Checking and merging are rules, and
a program follows them better. In a study of agents left to organize
themselves, one that had made itself the coordinator
[became the bottleneck](https://metr.org/blog/2026-11-20-q4-2026-capability-update/).

It comes after what makes a task need the user less: fewer conflicts between
branches, worktrees merged together as the usual way, and a review by an agent
that did not write the change. Nothing of it was built.

## Several users

Thought of by the owner on 2026-12-24, for much later and to be discussed
again: another person using the sessions of a machine that is not theirs.
