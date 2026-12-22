# ADR-0003: PTY-first agent integration with hook-based status

- Status: Accepted
- Date: 2026-12-22

## Context

Gypaete must drive several coding agents (Claude Code, Codex, Gemini CLI,
OpenCode) and show, for each, whether it is working, waiting for the user, or
done. There are two families of integration:

- Run the agent's own terminal interface in a pseudo-terminal (PTY). Universal
  and faithful, but Gypaete only sees characters.
- Speak a structured protocol with the agent, such as the Agent Client Protocol
  (ACP). Gypaete then knows about messages, tool calls, permission requests and
  diffs, and draws its own interface, but each agent's native interface and its
  specific features are lost, and support varies by agent.

The project owner chose the native interfaces first, with a hybrid later. A
real terminal is required in any case, for shells.

The agents provide hook systems: commands they run at defined points of their
life cycle. As of December 2026, Claude Code documents a `Notification` event
fired when it waits for input or permission; Codex has a `notify` setting and
hooks that the user must review and trust; OpenCode uses JavaScript/TypeScript
plugin modules. Gemini CLI has not been verified. Orca reports agent status
through hooks it manages, and OxiMux has a dedicated crate for agent status
hooks, according to their documentation.

## Decision

Agents run as their vendors' CLIs inside a pseudo-terminal.

Status comes from the agents' native hooks, installed and managed by Gypaete.
Each hook forwards its event to the daemon, tagged with a session identifier
that the daemon passed to the agent through its environment. Events map to four
states: working, waiting, done, exited.

Agent-independent signals (bell, notification escape sequences, title changes,
process exit) are a fallback and serve plain shells.

Per-agent knowledge lives in an adapter: how to launch, how to resume, which
hooks to install, how to map events to states.

A structured mode (ACP or similar) is planned after v1 as an additional mode.

## Consequences

- Anything that runs in a terminal runs in Gypaete, with all of its features.
- Authentication stays the vendor CLI's business: subscriptions and API keys
  both work, and Gypaete never handles model credentials.
- Status is reliable without parsing the screen.
- Gypaete has no structured view of the conversation. On a phone, the user
  reads a terminal interface designed for a wide screen. The phone client's
  value in v1 is status, notifications and short replies.
- Hooks are written into the agents' configuration. This must be transparent,
  scoped and reversible, and it means maintaining one hook dialect per agent.
- Codex will not run a new hook until the user has trusted it, so onboarding
  has a manual step.

## Alternatives considered

- **ACP first.** A unified interface, structured permissions and diffs, and a
  good phone experience. Rejected for v1 because it gives up the native
  interfaces the owner wants, and depends on adapters of uneven maturity. Kept
  as the planned second mode.
- **Inferring status by parsing terminal output.** No configuration to install.
  Rejected as the primary mechanism: it breaks whenever an agent changes its
  interface.
- **Vendor SDKs or headless modes.** Structured, but different for every agent,
  and not a terminal.

## References

- [Claude Code hooks guide](https://code.claude.com/docs/en/hooks-guide)
- [Agent Client Protocol](https://agentclientprotocol.com)
- [Orca documentation](https://orca.dev/), [OxiMux README](https://github.com/nhtera/OxiMux)
