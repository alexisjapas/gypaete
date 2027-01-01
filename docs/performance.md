# Performance

Responsiveness is the project's second priority, after stability (see
[product.md](product.md)). This document holds the measurements taken on the
milestone 0 prototype, the budgets derived from them, and what was measured
again in milestone 1, when the daemon came between the window and the
program. A budget is a tripwire, not a target: a change that crosses one needs
either a fix or a recorded decision to move the budget.

The principles that are meant to keep the numbers low are in
[architecture.md](architecture.md#performance-principles).

## What is measured

The desktop application samples two durations (`crates/gypaete-desktop/src/metrics.rs`):

- **Frame build:** the time the terminal view spends, on the UI thread,
  turning the terminal's state into drawing commands for one frame: sizing the
  grid, taking a snapshot of the screen, shaping text, issuing the commands.
- **Input latency, software part:** from the moment the application sends input
  to the program until the end of the first frame built after the program's
  reaction arrived. It includes the round trip through the pseudo-terminal and
  the program's own reaction time. Since milestone 1 it also includes the way
  there and back through the daemon and the session host: three processes and
  two sockets.

Both stop where our code hands the frame to GPUI. **They do not include** the
keyboard and the compositor delivering the key, GPU rendering, the compositor
presenting the frame, or the display. Measuring those needs a camera or
compositor support, not a timer. The numbers below are therefore a lower bound
on what a user perceives, and say nothing about the parts we do not control.

The terminal core has its own measurement, without any window
(`crates/gypaete-term/examples/throughput.rs`): how fast the emulator consumes
program output, and how long a snapshot of the screen takes.

## Reference setup

Measured on 2026-12-22 on one machine. Numbers from another machine are not
comparable with these.

| | |
|---|---|
| CPU | AMD Ryzen 9 5900HS, 16 threads |
| Graphics adapter | Integrated AMD Radeon (RADV RENOIR), Vulkan; the one GPUI selected |
| System | NixOS unstable, Wayland session |
| Build | `--release` (the workspace's release profile) |
| Window | 960 × 600, the default of the prototype; a grid of 112 columns × 34 rows at the default 14 px font |
| Scrollback | 10,000 lines, the default |

## Results of milestone 0

The prototype: one process, with the terminal inside the window's process.
Each range is the lowest and highest value over the runs.

**Typing** (`--bench-typing`: 300 characters typed 40 ms apart into `cat`,
which echoes them; three runs).

| | p50 | p95 | p99 | max |
|---|---|---|---|---|
| Input latency, software part | 0.74 to 0.77 ms | 0.98 to 1.03 ms | 1.09 to 1.17 ms | 7.67 to 8.31 ms |
| Frame build | 0.33 to 0.35 ms | 0.52 to 0.53 ms | 0.58 to 0.66 ms | 7.41 to 7.81 ms |

**Continuous output** (a program filling every row with colored text for four
seconds; two runs, about 465 frames each).

| | p50 | p95 | p99 | max |
|---|---|---|---|---|
| Frame build | 1.13 to 1.19 ms | 1.55 ms | 1.74 to 1.89 ms | 27.46 to 31.20 ms |

Each run has one frame far above the rest, which is where the maxima come
from. Its cause has not been investigated.

**Idle** (the window open on a program that prints nothing, observed for ten
seconds; two runs).

| | |
|---|---|
| CPU time consumed in 10 s | 0 and 10 ms |
| Resident memory | 137 MiB |
| Threads | 31 |

**Memory** (resident set size of the whole process, one window, one terminal).

| | |
|---|---|
| After the typing run | 137 to 138 MiB |
| After the continuous output run, scrollback full | 167 MiB |

Where that memory goes (graphics driver, glyph atlas, font data, scrollback)
has not been broken down.

**Terminal core** (no window; a 200 × 60 grid, 64 MiB of input per workload).

| | |
|---|---|
| Plain text | 66 MiB/s |
| Text changing color and style at every word | 93 MiB/s |
| One snapshot of the screen (12,000 cells) | 0.21 ms |

## Budgets

On the reference setup, at the reference window size. The margins, between
1.5 and 3 times the measured values, absorb the differences between runs while
still catching a regression.

For scale: a display refreshing at 144 Hz shows a frame every 6.9 ms, one at
60 Hz every 16.7 ms. Our share of a frame has to leave most of that to the GPU
and the compositor.

| Metric | Measured | Budget |
|---|---|---|
| Input latency, software part, p50 | 0.77 ms | 2 ms |
| Input latency, software part, p99 | 1.17 ms | 4 ms |
| Frame build under continuous output, p50 | 1.19 ms | 2 ms |
| Frame build under continuous output, p99 | 1.89 ms | 4 ms |
| CPU time while idle, per 10 s | 10 ms | 50 ms |
| Resident memory, one terminal, idle | 138 MiB | 160 MiB |
| Resident memory, one terminal, scrollback full | 167 MiB | 200 MiB |
| Emulator throughput, plain text | 66 MiB/s | at least 40 MiB/s |
| Snapshot of a 200 × 60 screen | 0.21 ms | 0.5 ms |

The latency budgets apply to the path a keystroke takes, whatever that path
becomes. From milestone 1 it crosses a process boundary between the desktop
client and the daemon
([ADR-0002](adr/0002-daemon-per-machine-with-thin-clients.md)); the budget does
not move because of that.

## Results of milestone 1

Measured on 2026-12-23 on the same machine, with the same build profile. The
window is 1180 × 660, the default at the time, of which the list of sessions
takes 200 pixels: a grid of 115 columns × 38 rows, slightly larger than the
reference grid. The daemon and the session host are separate processes,
started by the window. The window and its list have each grown by 60 pixels
since, which leaves the grid as it was; nothing was measured again.

**Typing** (`--bench-typing`, as above; three runs).

| | p50 | p95 | p99 | max |
|---|---|---|---|---|
| Input latency, software part | 1.33 to 1.40 ms | 1.67 to 1.71 ms | 1.81 to 1.82 ms | 1.90 to 2.28 ms |
| Frame build | 0.24 ms | 0.34 to 0.36 ms | 0.43 to 0.48 ms | 0.57 to 0.65 ms |

The daemon and the host add about 0.6 ms to a keystroke, at the median and at
the 99th percentile alike. Where that time goes has not been broken down: a
keystroke and the frame that answers it cross about ten threads in three
processes. The frame is cheaper to build than in the prototype, because the
window no longer takes the snapshot itself: it receives the rows that
changed. The slow frame seen in every run of the prototype did not show up.

**Idle** (the window open on `sleep`, the three processes observed for ten
seconds; one run).

| | CPU time in 10 s | Resident memory | Threads |
|---|---|---|---|
| Window | 10 ms | 136 MiB | 30 |
| Daemon, one session and one client | 0 ms | 4.3 MiB | 8 |
| Session host, shown in the window | 0 ms | 6.5 MiB | 7 |

**Memory per additional session** (four more sessions running `sleep`, which
no client looked at; one run).

| | |
|---|---|
| Each additional session host | 3.5 to 3.6 MiB |
| Daemon with five sessions | 5.2 MiB, 20 threads |
| Window with five sessions listed, one shown | 137 MiB |

These are sessions with an empty scrollback. What a session host weighs with
its scrollback full has not been measured.

Against the budgets:

| Metric | Milestone 0 | Milestone 1 | Budget |
|---|---|---|---|
| Input latency, software part, p50 | 0.77 ms | 1.40 ms | 2 ms |
| Input latency, software part, p99 | 1.17 ms | 1.82 ms | 4 ms |
| CPU time while idle, per 10 s, window | 10 ms | 10 ms | 50 ms |
| Resident memory, one terminal, idle, window | 138 MiB | 136 MiB | 160 MiB |

The latency at the median is at 70% of its budget, where the prototype was at
under 40%. Frame build under continuous output, memory with a full
scrollback and the terminal core were not measured again. There is no budget
yet for the daemon or for a session host.

## Results of milestone 2, so far

**What a hook costs.** Measured on 2026-12-23 on the same machine, with the
release build of `gypaete`. An agent runs `gypaete hook` each time it has
something to report, and waits for it to end
([ADR-0017](adr/0017-agent-status-from-hooks-given-at-launch.md)). The
figure is the time a shell takes to start `gypaete hook claude`, give it the
event and see it end, against a daemon with one session; 500 runs in a row,
three times, except the last line.

| What Claude Code says | Time per hook |
|---|---|
| A tool call starts (`PreToolUse`): reported to the daemon | 1.63 to 1.64 ms |
| A group of tool calls ended (`PostToolBatch`): reported | 1.61 to 1.63 ms |
| Something Gypaete does not report: read, then dropped | 1.51 to 1.53 ms |
| A permission to write a file of 1 MB: reported (100 runs, once) | 3.6 ms |

Reporting to the daemon and waiting for its answer is therefore about 0.1 ms
of the total; the rest is a process that starts and reads its input. Claude
Code runs two such hooks for a tool call that needs no permission. What
Claude Code itself spends around a hook was not measured, and there is no
budget for a hook yet.

Saying what the agent is doing
([ADR-0067](adr/0067-an-agent-tells-what-it-is-doing-in-words-that-hold-nothing-of-it.md))
is done in the first of these hooks. Measured on 2026-12-31, by turns with the
build before it, four times 500 runs each: 1.63 to 1.66 ms with it, 1.62 to
1.65 ms without. No difference can be told from the noise.

**What git costs.** Measured on 2026-12-23 on the same machine, with the
release build of `gypaete` and git 2.56.1, on a repository of three files.
The daemon runs git to place a session and to list or change worktrees
([ADR-0018](adr/0018-git-is-the-record-of-worktrees.md)), on threads of
their own: none of it is on the path of a keystroke. Each figure is the time
of one `gypaete` command, from a shell, averaged over the runs of a loop;
three loops each.

| Command | Time per command |
|---|---|
| `gypaete new -d -- true`, no repository known: git is not run (40 runs) | 4.9 to 5.0 ms |
| The same, one repository known, typed inside it: one `git worktree list` (40 runs) | 7.8 to 7.9 ms |
| The same, typed outside any repository (40 runs) | 7.7 ms |
| `gypaete worktree list`, one repository (100 runs) | 4.7 to 4.8 ms |
| `gypaete list`, for comparison (100 runs) | 1.8 ms |
| `git worktree list --porcelain -z` by itself (100 runs) | 2.4 ms |
| `gypaete new -d -w <new branch> -- true`: a branch and a worktree created (20 runs) | 29 to 40 ms |

Knowing one repository therefore adds about 3 ms to the start of every
session, which is one run of git. Creating a worktree took longer as there
were more of them: the three loops ran with up to 20, 40 and 60 worktrees. On
a real repository the checkout of the files dominates, and was not measured.
There is no budget for either yet.

**What it costs to tell what is left in the worktrees.** Measured on
2027-01-01 on the same machine, with the release build, on a copy of this
repository (550 files) with 17 worktrees of one merged commit each. Two rounds
of 20 runs of `gypaete worktree list`, while other work kept the machine busy,
so the figures are high: 21 ms a run before, 64 ms after. It is up to four runs
of git for each worktree, eight worktrees at once, away from the thread of the
window. In worktrees whose files were all written in the same second as their
index, git reads every file again each time: a debug build took 400 to 500 ms
there, until `git status` was run once in each.

**What the zoom costs.** Measured on 2026-12-25 on the same machine, with
the release build, the window at the size it opens with: `--bench-typing`,
twice at each zoom, the zoom written in the `settings` of a data directory
of its own. 50% is the smallest zoom, which gives the terminal the most
cells.

| | Zoom | p50 | p95 | p99 |
|---|---|---|---|---|
| Input latency, software part | 100% | 0.70 to 0.71 ms | 0.85 to 0.97 ms | 0.92 to 1.12 ms |
| Input latency, software part | 50% | 1.10 to 1.11 ms | 1.32 to 1.42 ms | 1.55 to 1.60 ms |
| Frame build | 100% | 0.16 to 0.18 ms | 0.24 to 0.25 ms | 0.29 to 0.30 ms |
| Frame build | 50% | 0.20 ms | 0.28 to 0.30 ms | 0.35 to 0.57 ms |

The smallest zoom stays within the budgets. Continuous output was not
measured with a zoom.

**What the zoom of the whole window costs.** Measured on 2026-12-26 on the
same machine, with release builds of before and after the zoom reached the
list, the tabs and the rest: `--bench-typing`, twice each, one after the
other, at 1240 × 660 in a compositor off screen (`gamescope --backend
headless`), while other builds kept the machine busy, with a load of 33 to
40. The two can be compared with each other, not with the other tables nor
with the budgets: the version before is over those of latency and memory in
these conditions too.

| | Zoom | Before | After |
|---|---|---|---|
| Frame build, p50 | 100% | 0.32 to 0.33 ms | 0.33 ms |
| Frame build, p50 | 50% | 0.37 ms | 0.37 to 0.38 ms |
| Input latency, software part, p50 | 100% | 3.34 to 4.11 ms | 3.05 to 3.67 ms |
| Input latency, software part, p50 | 50% | 3.15 to 4.55 ms | 2.76 to 2.90 ms |
| Resident memory after the run | both | 165.5 to 167.5 MiB | 167.0 to 169.4 MiB |

The frame build is that of the terminal alone. The budgets remain to be
measured again on a quiet machine, in a window on the screen.

## Reproducing

Inside the development shell, from the repository root. The window must stay
visible and untouched while a measurement runs.

```sh
# Typing: prints frame build, input latency and memory when it ends.
cargo run --release -p gypaete-desktop -- --bench-typing

# Continuous output: any command, with the statistics printed at exit.
cargo run --release -p gypaete-desktop -- --metrics -- \
  sh -c 'timeout 4 yes "$(printf "\033[31mlorem \033[32mipsum \033[1;34mdolor \033[0msit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore")"'

# Terminal core, no window.
cargo run --release -p gypaete-term --example throughput
```

Build both programs first (`cargo build --release --workspace`): the window
starts the daemon with the `gypaete` it finds next to itself. Set
`GYPAETE_RUNTIME_DIR` to an empty directory, so that the measurement gets a
daemon of its own and not one left by an earlier build.

Idle CPU time is read from `/proc/<pid>/stat` (fields 14 and 15, in clock
ticks) twice, ten seconds apart, while the application runs `sleep`; resident
memory from `VmRSS` in `/proc/<pid>/status`. The daemon's process identifier
is in `daemon.lock` in its runtime directory, and the session hosts are its
children.

The cost of a hook, with the release build of `gypaete` on the `PATH`:

```sh
export GYPAETE_RUNTIME_DIR="$(mktemp -d)" GYPAETE_SESSION=1
gypaete new -d -- cat     # session 1, and the daemon with it
echo '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"true"}}' > event.json
time sh -c 'i=0; while [ $i -lt 500 ]; do gypaete hook claude < event.json; i=$((i + 1)); done'
gypaete close 1
gypaete daemon stop
```

The time per hook is the real time divided by 500.

Nothing checks the budgets automatically yet. CI has no display and no graphics
adapter, so it cannot run the window measurements as they are.

## With the marble and the themes

Measured on 2026-12-23 on the same machine, with a release build and the
window at its default size of 1240 × 660, larger than that of the reference
setup, and before the window had tabs. Two typing runs as above, through the daemon.

| | |
|---|---|
| Input latency, software part | p50 0.98 and 1.03 ms, p99 1.77 and 1.83 ms |
| Frame build | p50 0.32 and 0.33 ms, p99 1.45 and 1.47 ms |
| Resident memory after the run | 149 and 150 MiB |

A square of marble of 256 × 256 pixels takes about 16 ms to compute, away
from the UI thread (`cargo run --release -p gypaete-marble --example slab`).
Only what a surface shows for the first time is computed. The marble was
drawn again after the typing runs, in squares of the same size. The build before
these changes was not measured in the same window: what they add is not
known.

## An agent at work

The mark of an agent that works moves: the window is drawn again twenty times
a second for as long as one works. Measured on 2026-12-23 on the same
machine, with a release build, the window at its default size on one session,
a stand-in for the agent that prints nothing, over ten seconds, twice for the
first two rows and once for the last.

| | CPU time of the window, per 10 s |
|---|---|
| The agent has nothing to do | 0 ms |
| The agent works, and prints nothing | 340 ms |
| The agent is done | 0 ms |

That is 3.4% of one core, on top of what an agent that prints costs. What the
graphics adapter and the compositor do for it was not measured, nor a window
with several terminals on the screen. The budget for an idle window is for
one in which nothing works, and is held.

The mark was a ring that turned when this was measured. It is the lids of the
eye since then, drawn as often. A release build took 350 to 400 ms per 10 s
with them the same day, in a window that was also being used meanwhile: this
says that the cost is of the same order, and not by how much it changed.

## The cards of topics at work

A light goes round the card of each topic an agent is at work on. Measured on
2027-01-01, not on the reference machine but on one with an AMD Ryzen 7 7800X3D,
while it was busy with other work, with a release build of the tests of the
window: the window is drawn off screen, at 1440 × 1100, on the page of a project
with nine agents at work. Two runs, each with the animations off and on twice,
200 frames each time.

| Drawing the whole window, p50 | Animations off | Animations on |
|---|---|---|
| The graph | 1.24 to 1.27 ms | 1.33 to 1.35 ms |
| The board | 1.09 to 1.10 ms | 1.17 ms |

The first 200 frames of the first run, with the animations off, are left out:
they took 1.84 ms. The p99 is between 1.1 and 2.1 ms in both columns, without a
difference that can be told from the noise.

Nine lights, with the eyes that move, thus take about 0.08 ms more for each
frame. The window is drawn twenty times a second for these eyes already, so
this is under 2 ms of each second, where drawing the whole page takes about
27 ms. It is within the budget of a frame, and the light needs no lower pace of
its own. What the graphics adapter and the compositor do for it was not
measured.

```sh
cargo test --release -p gypaete-desktop -- \
  --ignored --nocapture what_nine_agents_at_work_cost
```

## A line that falls

The line of a worktree that is merged or removed falls, and a bird eats what
is left of it: the window is drawn again twenty times a second meanwhile,
which is about half a minute for one worktree. Measured on 2026-12-23 on the
reference machine, with a release build, the window at its default size on one
session that runs `sleep`, over ten seconds, twice. The scene was started
over and over by a change made for the measurement.

| | CPU time of the window, per 10 s |
|---|---|
| Nothing falls | 0 ms |
| A scene plays | 450 and 460 ms |

That is 4.6% of one core while it plays. What the graphics adapter and the
compositor do for it was not measured.

## The eye of the icon that blinks

The icon of the notification area blinks when its menu is opened, and by
itself after two to eight minutes. Measured on 2026-12-24 on the same
machine, **while other programs were compiling**, with a release build of
the icon, in the panel of COSMIC 1.12.0 (`cosmic-panel` and its status
applet) on a session bus and in a compositor without a screen started for
this (sway 1.12, 120 Hz, a scale of 1.5). The menu was said to open ten
times, a second apart, twice. CPU time is the sum over the threads, from
`/proc/<pid>/task/*/schedstat`.

| CPU time | For one blink | At rest, per 60 s |
|---|---|---|
| Icon | 24 ms | 1.6 ms |
| Status applet of COSMIC | 70 and 71 ms | 0.4 ms |
| Panel of COSMIC | 31 and 33 ms | not told apart from what followed the blinks |

At one blink every five minutes, which is the average, that is less than
0.05% of one core for the three together. At rest the icon does not wake up
more than the build before did: a thread of a library wakes up twice a
second in both. Resident memory is 7.7 MB.

The lids close in eight steps, and are looked at sixty times a second: a
blink is about thirteen pictures in half a second. In pictures of the panel
taken every 6 to 10 ms, eleven or twelve changes were seen for a blink, 15
to 26 ms apart but for the time the lids stay closed. The applet reads the
pixels of each step, though it draws the file. With all six sizes, a blink
took 66 ms of the icon and about 150 ms of the applet: the steps are given
at one size only.

## The changes of a worktree

Measured on 2026-12-24 on the same machine, while it was busy with other
builds, with a release build of the tests of the window: the window is drawn
off screen, at its default size of 1240 × 660, with a daemon inside the test.
The worktree has one commit that adds 1000 files of 200 lines. Two runs, 200
frames for each line of the second table.

| From the keys that open the changes | |
|---|---|
| to the list of the 1000 files | 101 and 128 ms |
| to the lines of the first one | 103 and 129 ms |

| Drawing the whole window | p50 | p99 |
|---|---|---|
| With a terminal, which shows one word | 0.25 ms | 0.37 ms |
| With the changes | 1.10 ms | 1.71 and 1.87 ms |
| With the changes, a page further at each frame | 1.32 and 1.36 ms | 1.89 and 1.99 ms |

This is all that is done on the UI thread for a frame before it is handed to
the graphics adapter, for the whole window, where the frame build above is
that of the terminal alone. It is within the budgets of that one. Git and the
daemon work away from the UI thread, and from the thread of the daemon that
passes on the frames of the terminals. What typing in a terminal costs while
git compares a large worktree was not measured, nor the memory of a window
that shows one.

```sh
cargo test --release -p gypaete-desktop -- \
  --ignored --nocapture what_a_large_change_costs
```

## A selection in the history

The host counts the lines of a terminal since
[ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md),
and each frame says which lines it shows. That is work on the path of each
piece of output and of each keystroke, so the build before and the build
after were compared, on 2026-12-24 on the same machine, release builds, each
run of one followed by a run of the other. **Other programs were compiling
meanwhile**: these figures say whether the two builds differ, and are not to
be read against the budgets nor against the tables above. Each range is the
lowest and the highest value over the runs.

| | Before | After |
|---|---|---|
| Emulator throughput, plain text (the last four of five runs) | 62 to 65 MiB/s | 62 to 64 MiB/s |
| The same, colored text | 84 to 85 MiB/s | 82 to 84 MiB/s |
| Snapshot of a 200 × 60 screen | 0.19 ms | 0.19 ms |
| A key echoed by `cat`, without a window: 10th percentile (five runs of 6000) | 192 to 199 µs | 185 to 213 µs |
| The same, median, in the runs that nothing disturbed (four of five) | 207 to 242 µs | 196 to 246 µs |
| Frame build while typing, p50 (four runs) | 0.56 to 0.60 ms | 0.56 to 0.60 ms |
| Frame build while typing, p99 | 1.63 to 1.72 ms | 1.79 to 2.02 ms |
| Input latency of the window, p50 | 18.5 to 18.7 ms | 18.5 to 19.0 ms |
| Frames drawn in 6 s, of which 4 s of a program that prints numbers as fast as it can (three runs) | 107 to 111 | 109 to 112 |
| The same, for a program that prints one line over and over | 107 to 111 | 108 to 112 |

The echo is timed from the client library sending the key to its screen
showing it: the daemon, the host, the program and back, with a history that
is full. It was measured by a program written for it, which is not in the
repository.

Typing in the window was also measured earlier the same night, when more was
compiling: the figures of both builds were too scattered to compare. In the
runs kept here, the 99th percentile of the frame build is about 0.2 ms higher
each time. That is the third or fourth slowest frame of a run, and where it
comes from is not known.

The input latency of the window is far from the 1 ms of the tables above, in
both builds alike. Why was not looked into: it says nothing of the budget,
which is to be measured again on a machine that does nothing else.

The window takes about 2 MiB more, 153 to 156 MiB against 152 to 155 MiB.
Its heap did not grow: it is the part of its program file that is in memory.

What a selection costs while there is one, and copying a long one, were not
measured.

## Through iroh, on one computer

A trial for two computers in one window
([ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md)),
kept out of `main` on branch `iroh-trial`: two bridges of iroh 1.7.0 carry
the bytes of the socket of a daemon unchanged, without relay and without
address lookup, and a client of `gypaete-client` times a key echoed by `cat`
until its screen shows it, with no window. Measured on 2026-12-25 on the
same machine, release builds, **while other programs were compiling** (load
average between 3 and 25): these figures compare the paths with each other,
and are not to be read against the budgets. Each run is 300 keys 40 ms apart,
except where said.

| A key echoed by `cat` | p50 | p99 |
|---|---|---|
| Straight to the daemon (the two runs of three that nothing disturbed) | 0.36 and 0.38 ms | 0.62 and 0.86 ms |
| Through both bridges, on loopback (three runs) | 0.64 to 0.68 ms | 0.98 to 3.6 ms |
| Through both bridges, 2 ms of round trip added by the kernel (two runs of 200) | 2.7 and 2.8 ms | 3.3 and 3.5 ms |
| The same, 30 ms of round trip (two runs of 200) | 30.9 ms | 31.6 and 31.9 ms |
| The same, 30 ms ± 10 ms (one run of 200) | 30.1 ms | 45.8 ms |

The round trips were added with `netem`, in a network namespace of the user
that holds both bridges. A key costs one round trip and about 0.3 ms of the
bridges.

**Cuts.** The kernel dropped every packet of that namespace for a while,
with a client attached that typed a key every 100 ms.

| Cut | What the client saw |
|---|---|
| 5 s | Its screen again 1.0 s after the end of the cut |
| 10 s | 0.9 s after |
| 20 s | 3.5 s after |
| 40 s and 45 s | The connection given up 30 s after the cut began; a new one, tried during the cut, succeeded 5 s after it ended |
| The client side frozen for 10 s (`SIGSTOP`) | Its screen again at once |
| Frozen for 60 s | The connection lost as it woke, and its screen again 5 ms later |

A frozen process lets time run, which a computer that sleeps does not: a real
sleep is measured between two computers, below.

**Weight.** The trial program with the bridges against the same program
without them.

| | With iroh | Without |
|---|---|---|
| Program, stripped | 13.0 MB | 0.9 MB |
| Crates in its build | 336 | 60 |
| Clean release build (twice) | 209 and 166 s | 14 and 14 s |
| Starting and ending at once (500 starts, twice) | 2.04 and 2.05 ms | 1.43 and 1.45 ms |

Each bridge, connected and idle for 60 s: 4.3 and 4.6 ms of processor time,
about 160 wakeups (three a second), 14.5 to 14.7 MB of resident memory, three
threads. Connecting took 17 ms the first time, 3 to 4 ms afterwards.

## Through iroh, between two computers

The same trial between the laptop and the desktop computer of the owner, on
2026-12-25, both on the Wi-Fi of the same access point, nothing in between
but it: the laptop dials, the desktop serves its own daemon with one session
that runs `cat`. Release builds; the laptop was compiling other programs.

| | p10 | p50 | p95 | p99 | Max |
|---|---|---|---|---|---|
| `ping` of the desktop, 20 packets 0.2 s apart | | 3.5 ms (the lowest), 53 ms on average | | | 148 ms |
| A key echoed by `cat` through iroh, three runs of 300 keys 40 ms apart | 4.4 to 4.6 ms | 8.7 to 9.4 ms | 33 to 47 ms | 122 to 134 ms | 152 to 606 ms |

The spread is the one of the Wi-Fi, which `ping` shows as well: the bridges
add about 0.3 ms to a round trip.

**Cuts and sleep**, with a client attached that typed a key every 100 ms. The
times are those of the journal of the laptop: when its Wi-Fi left and joined
the access point, and when it went to sleep and woke.

| What the owner did | What the client saw |
|---|---|
| Wi-Fi off 29 s | The connection given up 36 s after the cut began, 7 s after the Wi-Fi was back; a new one at once |
| Wi-Fi off 66 s | Given up during the cut; a new connection 2.9 s after the Wi-Fi was back |
| Asleep 63 s | Its screen again 36 s after the wake, 32 s after the Wi-Fi was back |
| Asleep 305 s | 36 s after the wake, 29 s after the Wi-Fi was back |

After a sleep, the client waited for its connection to time out before
making another: the clock that QUIC times it with does not run while the
computer sleeps, and the desktop had forgotten that connection long before.
Dialing again when the Wi-Fi is back, as
[ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md)
asks, would have shown the screen about 3 s after it, as after the cut of
66 s: that was not tried.

## What crosses the link

Taken on 2026-12-26 on the desktop computer of the owner (AMD Ryzen 7
7800X3D), for
[ADR-0068](adr/0068-a-session-has-the-size-of-the-window-it-is-used-from.md).
Two links and two daemons on one computer, paired, in a network namespace of
their own that has nothing but its loopback interface; release builds. The
client was a throwaway program on the client library, on a grid of 200 by 50:
it asked for the next frame as a window does, 60 times a second at most.
"On the network" is what the loopback interface counted, headers of every
layer included, both ways.

The agent is a real Claude Code 2.1.358 in full screen, recorded once with
`script` on a grid of the same size, and replayed at its own pace: each case
had the same bytes.

| | Frames | On the socket, to the client | On the network | Packets |
|---|---|---|---|---|
| A shell where nothing happens, 40 s | 0 | 0 | 6.2 kB | 63 |
| An agent that answers, not shown, 18.5 s | 0 | 2.2 kB | 8.1 kB | 57 |
| The same, shown | 100 | 599 kB | 644 kB | 486 |
| 114 characters typed in Claude Code, 16 s | 130 | 1,052 kB | 1,114 kB | 615 |
| What Claude Code animates when it starts, 21 s | 121 | 6,778 kB | 6,986 kB | 1,080 |
| Lines of 200 random characters without end, 10 s | 598 | 70.8 MB | 72.8 MB | 9,252 |
| A long document printed without end, 10 s | 598 | 22.4 MB | 23.1 MB | 4,178 |

The answer was 3.5 kB of text, for which Claude Code printed 85 kB. It printed
42 kB while its prompt was typed, and 241 kB for its animation.

None of this was measured between two computers: a slower network answers
later, and is asked for fewer frames.

The table is that of a link that carries the bytes as they are, as it did
until that day and still does with a computer whose link is older. Compressed
(`squeeze.rs`), with the same recordings:

| | On the network before | Compressed | |
|---|---|---|---|
| An agent that answers, shown | 644 kB | 109 kB | 5.9 times less |
| 114 characters typed in Claude Code | 1,114 kB | 72 kB | 16 times |
| What Claude Code animates when it starts | 6,986 kB | 280 kB | 25 times |
| Lines of 200 random characters without end, 10 s | 72.8 MB | 15.5 MB | 4.7 times |

What it costs, on the messages of these recordings, one after the other on one
core: at worst 0.18 ms to compress a message and to read it back, for one of
120 kB, and less than 0.01 ms on average while one types or an agent answers.

A key echoed by `cat` through both links, from the client that sends it to
the screen that shows it, 250 keys each time, a pair of links that compress and
a pair that do not running at the same time, four times: p50 of 0.44, 0.50,
0.50 and 0.52 ms compressed, and of 0.44, 0.50, 0.50 and 0.53 ms not. The p99
were between 0.58 and 1.13 ms, on either side. That key took 357 bytes of the
network, and 1,434 without.

### An agent without its terminal

Taken on 2027-01-01 for
[ADR-0072](adr/0072-an-agent-can-be-a-conversation-that-gypaete-draws.md), on
the same computer and in the same way: two links that compress and two daemons
in a network namespace with only its loopback interface, release builds, a
client on a grid of 200 by 50, and the bytes of that interface both ways.

The real Claude Code 2.1.358 was recorded on each request in its terminal and
without it, and replayed at its own pace. It was asked to write a file back word
for word, so that the answer is the same 2,695 bytes on both sides. In the terminal its request is typed first, in 16 s;
without it, nothing crosses until it is sent, and what sends it is counted with
the answer.

| | In its terminal | Without it |
|---|---|---|
| A request of 114 characters is typed | 45.7 kB, 585 packets | nothing |
| The answer, 8 s | 54.3 kB, 210 packets | 11.5 kB, 95 packets |
| The same, not shown | | 3.9 kB, 24 packets |
| The request of a turn that runs a command is typed | 44.3 kB, 574 packets | nothing |
| That turn: a command of 15 s, then a sentence, 21 s | 61.2 kB, 770 packets | 9.6 kB, 69 packets |
| The same, not shown | | 4.9 kB, 41 packets |

With its request, the answer takes about 9 times less, and the turn 11 times.

The window asks another computer for what is new five times a second at most,
which is what the table has. The journey of a small piece costs more than the
piece:

| How often what is new is taken, at most | The answer | The turn |
|---|---|---|
| 60 times a second | 33.2 kB, 389 packets | 10.6 kB |
| 10 times a second | 14.6 kB, 139 packets | 9.7 kB |
| 5 times a second | 11.5 kB, 95 packets | 9.6 kB, 69 packets |

On one computer the window takes what is new as it comes. The client of the
measure was a throwaway program that waits as the window does, not the window.
None of this was measured between two computers.

## Through a relay

`gypaete-link` with the relays of
[ADR-0069](adr/0069-one-relay-at-a-time-and-what-a-refused-stranger-can-see.md),
on 2026-12-31: release builds, two links with directories and throwaway keys
of their own, in network namespaces of one computer, each behind a simulated
NAT, and the public European relay, some 25 ms away. **Other programs were
compiling** (load average between 15 and 60): the figures compare the paths
with each other, and are not to be read against the budgets.

| A key echoed by `cat`, three runs of 300 keys 40 ms apart | p50 | p99 |
|---|---|---|
| Straight to the daemon | 0.41 to 0.76 ms | 1.0 to 2.8 ms |
| Through both links, directly, on loopback | 1.3 to 2.8 ms | 4.0 to 6.5 ms |
| Straight to the daemon, in the same minute as the line above | 1.3 to 2.4 ms | 3.2 to 4.5 ms |
| Through both links and the European relay | 51 to 56 ms | 116 to 152 ms |

| A link that does nothing, over 5 to 6 minutes | Processor | Wakeups | Received and sent |
|---|---|---|---|
| "From anywhere" off, not connected | 0.5 ms a minute | 0.3 a second | nothing |
| On, at the relay, not connected | 19 ms a minute | 1.8 a second | 73 MB a day |
| On, connected through the relay | 28 and 29 ms a minute | 4 a second | 108 and 112 MB a day |

The traffic of a day is computed from these minutes. It is that of iroh, which
looks for its address every 20 to 26 seconds and keeps its connection to the
relay alive. The local network was off for these. Resident memory was 13 to
23 MB.

**Finding each other again.**

| What happened | Until the other computer answers |
|---|---|
| The other computer went to another network, both at the relay | 1.4 s for a command, of which the first second looks for a direct way |
| No network for 40 s | 4.9 s after it was back |
| The relay stopped, a second one in the list (in a test, on loopback) | 5.3 s |

## Not measured yet

- End-to-end latency, from the key press to the photons.
- Start-up time, from the command to the first frame.
- Larger windows. Frame build grows with the number of cells drawn; the budget
  above only covers the reference grid.
- Where the 0.6 ms the daemon and the host add to a keystroke go.
- Continuous output through the daemon: frame build, and how many frames a
  client is sent.
- A session host with a full scrollback, and the window showing several
  sessions one after the other.
- Other graphics adapters, X11, other machines.
- Running a real agent for hours: memory over time.
- What an agent spends around each hook, beyond the hook itself, and what
  the hooks add up to over a long session.
- Creating a worktree of a repository of a real size, and what its setup
  script adds.
- How long it takes, with many worktrees, before a line says whose way its
  merge is in: the trials run away from the listing, one after the other.
- Listing worktrees with many repositories: git is run once for each, one
  after the other.
- What the list of worktrees adds to the start of the window: it is asked
  for once before the window opens, and again each time the daemon says
  that its worktrees changed.
