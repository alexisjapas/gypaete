# ADR-0025: The daemon knows a list of agents, finds those that are installed, and keeps which are offered

- Status: Proposed
- Date: 2026-12-23
- Refines: [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md),
  [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md)

## Context

An agent was started from the window by opening a terminal and typing its
name, or by typing its command in the prompt for a task. On 2026-12-23 the
owner asked to start an agent directly, and for a place where the agents
are managed: Gypaete looks at what is installed on the machine, and the
user chooses which of those the `+` offers. The owner has four agents
installed and uses one.

The facts:

- Agents run as the programs of their vendors, in a pseudo-terminal
  ([ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md)).
  Starting one is starting a program.
- Gypaete is told what an agent does only where it has an adapter for it
  ([ADR-0017](0017-agent-status-from-hooks-given-at-launch.md)). Today that
  is Claude Code. Codex is the second one planned.
- On the machine of the owner, on 2026-12-23, `claude --version` answered
  2.1.347, `codex --version` 0.177.4, `opencode --version` 2.5.1 and
  `vibe --version` 3.2.2, which calls itself "Mistral Vibe". Only Claude
  Code was ever started in a session of Gypaete.
- The window is not the only client. What is chosen in one window has to be
  what the next one offers.

## Decision

**`gypaete-agents` holds the list of the agents Gypaete knows by name**: a
name for the protocol, a name for a person to read, and the program that
starts it. Today: Claude Code (`claude`), Codex (`codex`), OpenCode
(`opencode`) and Mistral Vibe (`vibe`).

**An agent is installed when its program is found.** The daemon looks for
an executable file of that name in the directories of a `PATH` that the
client gives, the absolute ones only, when it is asked for the agents
(`ListAgents`), and not otherwise. The client gives the `PATH` its sessions
are started with: an agent is installed if it can be started from there.
The answer says where each program was found, and a tab starts that file.

**The daemon keeps which agents are offered, and which one is preferred**,
in `agents.json` in the data directory. `SetAgents` replaces the whole
choice, and clients that subscribed are told that it changed. Until a
choice is made, every agent that is installed is offered and the first of
them, in the order of the list, is preferred. An agent that is not offered
is not preferred.

**What the choice does is for each client to say.** In the window, the `+`
above the tabs offers a terminal, then each agent that is offered and
installed, and the `+` of a repository starts the one that is preferred in
a new worktree
([ADR-0024](0024-the-window-shows-worktrees-with-tabs.md)). The agents are
chosen in the window, where the terminal is, from "Settings…" under the
list.

**An agent of the list without an adapter is a program like another.** It
is started and shown. Its status is not, it sends no notification, and
after a stop it is started again as any program is, and not in its
conversation ([ADR-0023](0023-sessions-are-kept-and-started-again-on-request.md)).
The answer to `ListAgents` says which agents report, and the window shows
it.

## Consequences

- Starting an agent is a click, and what is offered is only what the user
  wants to see.
- A new agent is a line in the list and a new build. An agent the list
  does not hold is still started as before, by its command.
- Being in the list promises little: only that the program is started.
  What is shown of an agent depends on its adapter, and the window has to
  say so for each.
- Only the name of the file is looked at. Another program called `vibe` or
  `codex` would be taken for the agent. Nothing is run to find out.
- What is installed depends on the `PATH` of who asks: two clients that
  were started differently can be told differently.
- The choice is one for the daemon, and so for every repository.
- `agents.json` is a third file of our own in the data directory, to move
  into the database with the others
  ([ADR-0018](0018-git-is-the-record-of-worktrees.md)). It is a preference
  that the daemon writes, where the configuration of the user is meant to
  be text files the user writes: which of the two this choice is in the
  end is open.
- A file that this build cannot read is not written over, and the agents
  are not listed until it is dealt with: the window says why, offers no
  agent meanwhile, and still opens terminals.

## Alternatives considered

- **Find out by running each program**, with `--version`. It tells the
  agent from a program that only has its name, and its version. It runs
  programs nobody asked for, each time the list is wanted, and takes as
  long as they do.
- **Let the user add any command as an agent.** Nothing to release for a
  new agent. It is a list to edit and to keep; the prompt for a task
  already starts any command, and the owner asked for what is installed to
  be found.
- **Keep the choice in the window.** No request, no file. Another window,
  or another client, would offer something else.
- **Offer every agent the list holds.** Nothing to choose. Three entries
  out of four would be noise for the owner, and an agent that is not
  installed would be offered.

## References

- [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md),
  agents in a pseudo-terminal.
- [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md), what an
  adapter does.
- [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md), where an agent
  is started from.
