# ADR-0017: Agent status from hooks given at launch, kept by the session host

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md)

## Context

[ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md) decided
that the status of an agent comes from the agent's own hooks, that each hook
forwards its event to the daemon tagged with a session identifier passed
through the environment, and that what differs between agents lives in an
adapter. It left open how hooks are installed, what travels to the daemon,
who keeps the status and how events become a status. Milestone 2 needs
answers, starting with Claude Code.

ADR-0003 asked for the installation to be "transparent, scoped and
reversible", because it expected hooks to be written into the agents'
configuration files.

What was observed on 2026-12-23 with Claude Code 2.1.347, by running it with a
hook that logs what it receives:

- `claude --settings <file-or-json>` takes more settings for one run. Hooks
  given that way are added to those of the user and of the project: both
  ran. When the option is given twice, only the last one is read.
- A hook is a command that receives one JSON object on its standard input. It
  inherits the environment of the agent, variables set by whoever started the
  agent included.
- A turn is `UserPromptSubmit`, then for each tool call `PreToolUse`, then
  `PostToolBatch` once every tool call of a group has run or was refused, then
  `Stop`.
- When the agent needs the user, `PermissionRequest` is sent as soon as the
  dialog is shown, with the name of the tool and what it was given. This is
  also how a question to the user arrives (the tool is then
  `AskUserQuestion`), in every permission mode tried, `auto` included. A
  `Notification` of type `permission_prompt` follows six seconds later and
  says nothing of what is waited for.
- When the user accepts, nothing is sent until the tool has finished
  (`PostToolUse`, `PostToolBatch`). When the user refuses, the turn ends with
  `Interrupt` and no `Stop`.
- A helper sub-agent ends about a second after each turn (`SubagentStop`, with
  an `agent_id`). The events of sub-agents carry that field; those of Claude
  Code itself do not.
- `SessionStart` is sent when Claude Code starts, before any prompt, and
  `SessionEnd` when it is left.

The mapping below relies on these observations. The
[hooks reference](https://code.claude.com/docs/en/hooks) describes the same
events; it does not say whether hooks given with `--settings` are added or
replace the others, which is why it was tried.

## Decision

**Hooks are given to the agent when it is started, and nothing is written to
a file of the user.** For Claude Code, the daemon writes a settings file that
holds the hooks in a directory of the session, `agents/<session>/` in the
runtime directory, and starts the agent with `--settings <that file>` ahead of
the arguments that were asked for. If the user gave `--settings` themselves,
their settings are read and the hooks are added to them, after their own
hooks, because Claude Code would otherwise read only one of the two. Settings
that cannot be read are an error for whoever asked for the session, not a
session without status. The file is removed when the session is closed, and
by the next daemon for a session that ended without one.

**A session is started as an agent when its program is named like one**
(`claude`), or when the client says so: `CreateSession` carries the name of
an agent, or `none` for a plain program. The session is described to clients
by the command that was asked for, not by the one that was run.

**Each hook runs `gypaete hook <agent>`.** That command reads what the agent
says, turns it into an event through the agent's adapter in `gypaete-agents`,
and sends it to the daemon as an ordinary request of the client protocol. It
finds the session in `GYPAETE_SESSION` and the daemon in
`GYPAETE_RUNTIME_DIR`, which the daemon sets for the program of every
session. It always succeeds, whatever happens, and prints nothing, because an
agent takes what a hook prints and how it ends for an answer. The one
exception is the start of a conversation, where what it prints is meant for
the agent: that is how it is told of the commands of Gypaete
([ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)). It never starts
a daemon, and waits at most two seconds for each thing it expects from one.
Hooks are synchronous, so that two events are taken in the order the agent
sent them.

**What travels is an event in Gypaete's own terms, not the agent's.** There
are seven kinds: the agent started, a turn started, the agent is active, it
is blocked, it is unblocked, a turn ended, the agent ended. An event carries a
few words to show (what is waited for, the first line of what the agent last
said) and, for waits, a key that says who waits: empty for the agent itself,
the identifier of a sub-agent otherwise.

**The session host keeps the status**, next to the terminal state and for the
same reason ([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)):
it must still be there when a daemon comes back. The host derives it from the
events with one rule: the session is *waiting* as long as one wait is not
over, and otherwise it is what the last turn event said. A wait ends when its
key is unblocked, when the turn of its key ends, or when a new turn starts.
What another sub-agent does never ends it. The status is part of the
description of the session, so clients learn of it the way they learn of a
title or an exit.

**There are five states, one more than ADR-0003 named:** *idle* (the agent is
there and nothing was asked of it yet), *working*, *waiting*, *done* (it
finished its turn and waits for the next request), and none at all for a plain
program. *Exited* remains what it was: the program of the session ended. Idle
was added because a session that has just started is neither working nor
done, and showing it as done would announce results that do not exist.

**For Claude Code the mapping is:** `SessionStart` (except after a
compaction) is started; `UserPromptSubmit` is a turn that starts;
`PreToolUse` is activity; `PermissionRequest` and the `permission_prompt`
notification are a wait; `PostToolBatch` ends the waits of whoever sent it;
`Stop`, `StopFailure` and `Interrupt` end the turn; `SessionEnd` is ended.
Events of sub-agents only ever start or end a wait.

**Clients show the status and the desktop application tells the user** through
the system's notifications when a session starts waiting, or finishes a turn
it was seen working on, unless the user is looking at that very session.

## Consequences

- Nothing of the user's is modified, so there is nothing to uninstall and
  nothing to get wrong in a file Gypaete does not own. The installation is
  transparent (the file can be read while the session runs), scoped (it
  concerns one process) and reversible (it disappears with the session).
- A `claude` typed by hand in a shell session reports nothing: only a session
  started as an agent has hooks. Covering that case means hooks in the user's
  own configuration, which this decision avoids. It is recorded as a gap.
- An agent started with `--bare` or `--safe-mode` runs no hook and shows no
  status.
- Each hook is a process: 1.6 ms measured for one report (see
  [performance.md](../performance.md)), once per tool call and once more per
  group of tool calls. An agent that runs a tool spends far longer waiting
  for its model.
- Between the moment the user accepts a permission and the end of the tool
  that needed it, the session still shows *waiting*: Claude Code sends
  nothing in between. A long command that was just approved looks like it
  waits. The error is on the side that makes the user look, not on the side
  that hides a wait.
- A turn that starts without a prompt shows *working* from its first tool
  call only. One woken by a background task was thought to be such a turn, and
  is not: see
  [ADR-0039](0039-tasks-in-the-background-keep-an-agent-at-work.md), which
  also has an agent that waits for such a task stay *working*.
- `StopFailure` could not be provoked and is mapped from its documentation
  alone.
- The mapping depends on what Claude Code sends. It was observed with one
  version; a version that changes its events changes the status, and the
  tests hold what was observed so that the difference can be told.
- The host learns one more thing, and stays free of anything specific to an
  agent: it knows events and waits, not Claude Code.
- The protocol gains a request and four fields of a session, all additions
  (ADR-0014).
- A second agent needs an adapter (how to start it, what its hooks mean) and
  nothing else, if the seven kinds of events are enough for it. Codex is the
  test of that, later in milestone 2.

## Alternatives considered

- **Writing the hooks into `~/.claude/settings.json`**, guarded by the
  session variable so that they do nothing outside Gypaete. It would cover an
  agent typed by hand in a shell. Rejected as the first mechanism: it edits a
  file the user owns and other tools edit, needs an install and an uninstall,
  and can be left behind. It remains possible as an opt-in addition.
- **Giving the settings as JSON on the command line** instead of a file.
  Nothing to clean up, but the hooks are then only visible in the arguments of
  a process, and the user's own `--settings` would still have to be merged.
- **A Claude Code plugin** loaded with `--plugin-dir`. More machinery for the
  same hooks. Its documentation names a variable, `CLAUDE_CODE_PLUGIN_DIRS`,
  that loads plugins for every Claude Code started below the process that
  sets it. Since the daemon sets the environment of every session, that
  could make an agent typed by hand in a shell session report too. It was
  read on 2026-12-23 and not tried.
- **Sending the agent's raw event to the daemon and translating there.** The
  payload can be large (a permission to write a file carries the file), and
  the translation would run in the process that must stay available.
- **A request that sets the status directly.** Simple, but what the agent
  sends is not a status: a sub-agent that finishes a tool while another one
  waits would overwrite "waiting" with "working". Events and keyed waits make
  the result independent of how the events interleave.
- **Keeping the status in the daemon.** It would be lost with the daemon, and
  the agent does not repeat itself.
- **Asynchronous hooks**, which Claude Code offers and which cannot slow it
  down. Their order is not guaranteed: a late "active" after "turn ended"
  would leave a finished session shown as working.
- **Guessing from the screen or from what the user types** that a permission
  was answered. Rejected with screen parsing in ADR-0003; a wrong guess here
  hides a wait.

## References

- [Claude Code hooks reference](https://code.claude.com/docs/en/hooks) and
  [CLI reference](https://code.claude.com/docs/en/cli-reference), read on
  2026-12-23.
- `crates/gypaete-agents/src/claude.rs`, whose tests hold the events observed.
