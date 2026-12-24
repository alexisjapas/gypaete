# ADR-0039: Tasks an agent left in the background keep it at work

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md)

## Context

An agent can end its turn while a sub-agent or a command it started still
runs in the background, and go on once that ends. Gypaete showed it as *done*
meanwhile: the owner was told that a worktree had finished while its agent
waited for its tests.

What was observed on 2026-12-24 with Claude Code 2.1.347 and Haiku 5.5, by
running it with a hook that logs what it receives:

- `Stop` carries `background_tasks`: for each one that runs, an identifier, a
  type (`shell`, `subagent` and `monitor` were seen), a status and a
  description, and the command of a shell or a monitor. The list was right
  each time.
- When a command, a sub-agent or a monitor ends, Claude Code starts a turn by
  itself, with a `UserPromptSubmit` whose prompt is a `<task-notification>`,
  and ends it with a `Stop`. ADR-0017 had such a turn begin without one.
- A development server is told as a build is: a `shell` that is `running`. It
  is in the list at the end of every turn, for as long as it runs.
- A sub-agent the user stops starts such a turn too. A command the user stops
  from the list of Claude Code sends nothing at all.
- `Interrupt` does not carry the list.
- `Notification` of type `idle_prompt` comes a minute after a turn, whether
  something runs in the background or not.
- When a sub-agent in the background asks for a permission, its
  `PermissionRequest` carries its `agent_id`, and the `permission_prompt`
  notification that follows six seconds later does not. That second wait was
  only ended by the next turn: the session showed *waiting* long after the
  user had answered.
- When an agent publishes an artifact, Claude Code starts by itself a watch of
  it that does not end with the work. `Stop` lists it as a `monitor` that is
  `running`, described as `live updates for artifact <address> (auto-armed on
  publish)`, without a command. A monitor the agent opens on a WebSocket has
  the same fields, and no command either: only the description tells them
  apart. The agent does not choose that description.
- `session_crons` lists the prompts that are scheduled. The turn one starts is
  like any other.

Claude Code itself says "Waiting for 1 background agent to finish" for a
sub-agent, and "done · 1 shell still running" for a command.

## Decision

**A turn that ends with tasks in the background leaves the agent *working*.**
There is no new state. Everything that waits for the end of the work then
waits by itself: the notification, "Review" and "Merge", the messages to the
agents of late worktrees
([ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)),
and the removal of a worktree that is merged.

**The line says what is waited for:** `working · in background: Run the
tests` for one task, in the words of the agent, and `working · 3 background
tasks` for several.

**Commands count, unless the agent says that they do not end.** When its
conversation starts, Claude Code is told to begin the description of a command
that does not end by itself, such as a server, with `Server:`. Those are left
out; an agent with nothing else in the background is *done*.

**What counts** is a command, a sub-agent, a monitor or a workflow. A task of
another type is not waited for, since what follows its end was not seen, and
neither is a prompt that is scheduled for later. The watch of an artifact is
left out too: a `monitor` without a command whose description starts with
`live updates for artifact`. The other monitors count.

**The number of tasks travels with the end of the turn and with the
session**, so that whoever has to can tell an agent between two turns from one
that is in the middle of one. The user can send it their comments then
(ADR-0032). What Gypaete writes by itself waits for the real end.

**A wait that the agent tells of itself without saying what for adds nothing**
when a sub-agent already waits.

## Consequences

- An agent that forgets the mark on a server is shown at work, with the
  description of the server on its line, until a turn ends without it.
- If Claude Code words the watch of an artifact in another way, an agent that
  published one is shown at work again for as long as the watch lasts.
- A command the user stops by hand in Claude Code is still shown as running
  until the end of the next turn.
- A turn the user interrupts is *done*, whatever it left in the background.
  What it left wakes the agent when it ends, and the status is right from
  then on.
- An agent that sleeps until a scheduled prompt is *done* meanwhile.
- A few sentences are added to the start of each conversation of Claude Code,
  outside of repositories too, where nothing was said to it before.
- The status is derived in the host: a session started before has it from the
  next time it is started. Its host says *done* with the words about the
  background.
- Workflows are counted from the documentation of Claude Code alone.
- Codex 0.177.4 cannot say it: the schema of the input of its `Stop` hook, read
  in its program, has no list of what still runs. It is shown *done*, as
  before.

## Alternatives considered

- **A state of its own**, such as *in background*. Every client and every rule
  that waits for the end would have to learn of it, to do what they do for
  *working*.
- **Counting sub-agents only**, as Claude Code does on its screen. A server
  would never be an issue. The case that was reported was a command: agents
  here run their tests that way, and say that they will go on after.
- **Recognizing servers by their command.** Nothing to ask of the agent, and
  wrong in both directions: any script can be one.
- **Giving up on a command after some time.** It needs a timer, and a long
  build is not told from a server any better.

## References

- [Claude Code hooks reference, "Stop input"](https://code.claude.com/docs/en/hooks#stop-input),
  read on 2026-12-24.
- `crates/gypaete-agents/src/claude.rs` and `crates/gypaete-host/src/status.rs`,
  whose tests hold what was observed.
