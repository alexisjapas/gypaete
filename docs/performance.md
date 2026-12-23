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
window is 1180 × 660, the new default, of which the list of sessions takes
200 pixels: a grid of 115 columns × 38 rows, slightly larger than the
reference grid. The daemon and the session host are separate processes,
started by the window.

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

Nothing checks the budgets automatically yet. CI has no display and no graphics
adapter, so it cannot run the window measurements as they are.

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
