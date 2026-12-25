# ADR-0011: Mediated rooms for inter-agent communication

- Status: Accepted
- Date: 2026-12-22
- Note: off the roadmap since 2026-12-23, see [ideas](../ideas.md)

## Context

Coding agents can already start sub-agents by themselves. What the owner wants
is different: after discussing a problem separately with two existing agent
sessions, ask them to reach an agreement and write one consolidated summary.
Each session keeps the context of its own conversation, which is the value of
using existing sessions rather than new ones.

The stated risk is that two agents talking to each other never stop.

Agents run in pseudo-terminals
([ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md)), so
there is no structured channel into them. Two things are universally available:
the daemon can type into an agent's terminal, and every coding agent can run a
shell command. Hooks tell the daemon when an agent is idle.

hcom, an existing tool that lets agents message each other through hooks and a
local database, has agents send messages with a CLI command. Its README does
not describe a mechanism that bounds a conversation.

## Decision

Inter-agent communication happens in rooms. A room has participants (existing
sessions), an instruction from the user, a round budget, and a designated
rapporteur.

- The daemon is the sole router. Agents never address each other directly.
- Delivery: the daemon types the message, labelled with its origin, into the
  recipient's terminal when hooks report it idle.
- Reply: the agent runs a Gypaete CLI command. An MCP server may be added
  later as a second way to reply.
- Turn-taking is strict: one message is delivered to one participant at a
  time, and the daemon waits for the reply.
- Each turn has a time limit. If it expires, the room pauses and the user
  decides.
- The room ends when all participants declare agreement or when the budget is
  used up. The rapporteur then writes the summary, including whatever remains
  in disagreement.
- The user can watch the exchange live, pause it, stop it, or intervene. The
  whole exchange is stored.

## Consequences

- Termination is guaranteed by construction: the daemon counts every delivery
  and stops at the budget, whatever the agents write.
- Works with any agent that runs in a terminal, without per-agent integration
  beyond the status hooks.
- Depends on agents following the instruction to reply through the CLI. An
  agent that does not is caught by the turn time limit, not by design.
- Typed messages reach the agent as user input. They must be clearly labelled
  as coming from another agent, and they are a channel through which one agent
  can try to steer another; each agent's own permission system stays in force.
- Every round costs tokens on every participant. The budget is also a cost
  control, and its default has to be chosen conservatively.
- Depends on reliable idle detection, so rooms cannot ship before hook-based
  status.

## Alternatives considered

- **Free messaging between agents.** Most flexible, and enough for delegation.
  Rejected as the base because nothing bounds it.
- **An MCP server exposed by the daemon.** Structured, and discoverable by the
  agent. Requires configuring each agent, and an idle agent still has to be
  woken up by typing into its terminal. Planned as an addition.
- **A general agent-to-agent protocol.** Designed for networked agent
  services, more than this scenario needs.
- **The user relays by hand.** The status quo; it works and it is tedious.

## References

- [hcom](https://github.com/aannoo/hcom)
- Orca coordinates worker agents through its CLI, according to its
  [README](https://github.com/stablyai/orca) (December 2026).
