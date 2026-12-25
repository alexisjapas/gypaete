# ADR-0047: An agent is told that its proposal was dismissed, at once with a reason, at its next turn without

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  [ADR-0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md),
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)

## Context

"Dismiss" on a session an agent proposed (ADR-0031) forgot it and told no
one. The agent went on believing that it waited, and the user had to tell it
by hand. The owner asked on 2026-12-25 that the agent that proposed it be
told, with a reason in their own words when they want to give one, without
slowing down whoever does not.

A message written in the terminal of an agent (ADR-0033) wakes it: it is a
turn, which reads all of its conversation again, to answer "noted". With a
reason, the words of the user may matter at once. Without one, nothing
presses: what matters is only that the agent stops believing that the
proposal waits, by the next time it acts.

ADR-0017 has `gypaete hook` print nothing, so that it does not change what the
agent does, with one exception: the start of a conversation, where what it
prints tells the agent of the commands of Gypaete. Claude Code also takes
what the hook of `UserPromptSubmit` gives as `additionalContext`, with what
the user asked, at no cost of a turn.

## Decision

**The window has a box beside "Dismiss"**, which says "Reason" until it is
clicked. Dismiss is as before; with words in the box, Enter or Dismiss sends
them with it. `DismissProposal` carries the reason, empty when there is none.
The owner chose this over an arrow on Dismiss and over a right-click, on
drawings in light and dark.

**With a reason, the agent is written a message** as soon as it is at rest,
as for an answer (ADR-0043): the proposal, what it was about, the reason, and
that there is nothing to do again for it.

**Without, it is told as its next turn starts.** The hook that reports the
start of a turn of Claude Code says that it takes a note. The daemon answers
it with what it holds for that session, if anything, and the hook prints it
as `additionalContext`. This is a second exception to the hook that prints
nothing. A message that is held when the turn starts goes with the note
instead, and one that is written takes along those dismissed without a
reason: the agent is told once.

**Only an agent that can be given a message is told**, Claude Code so far,
while its session runs. A proposal that its agent replaces by another of the
same name tells nothing, nor one whose session stopped: what was held for it
is forgotten. It is all in memory, as the proposals are.

**`gypaete propose` says that it would be told**, to an agent that can be.

## Consequences

- The user writes a reason only when they want to, and is not asked for one.
- A dismissal without a reason costs nothing, but an agent that has no
  other turn before its session ends is never told. That matters little: it
  had nothing to do with it.
- The note is not seen in the terminal. The user sees the message of a
  reason, and the answer of the agent to it.
- A hook of before does not say that it takes a note, and is answered `Ok`
  as before: the note waits for one that does. A daemon of before ignores
  the reason, and tells nothing.
- Tried in tests only, with a stand-in for Claude Code. Whether Claude Code
  2.1.347 does what the note says, keep it in mind and do what it is asked,
  was not tried.
- Codex, which takes no message, is told nothing.

## Alternatives considered

- **Always a message.** The agent learns it at once, and it shows in its
  terminal, but each dismissal costs a turn on its whole conversation, for
  nothing to do.
- **Always at the next turn.** The cheapest. A reason, which the user took the
  time to write, would wait for a turn that may come late, or never.
- **A hook that hands the message over at once**, as rejected in ADR-0033: an
  agent at rest runs no hook. Here the note is not for now but for the next
  turn, which runs one.
- **Telling the agent that passes a request on to another one that the user
  withdrew it** (ADR-0038), the same way. Considered, and left out: that agent
  was told to go on with its own work, and waits for nothing from it.

## References

- `crates/gypaete-daemon/src/proposals.rs`, `messages.rs` and `registry.rs`,
  `crates/gypaete-cli/src/main.rs` (`hook`), `crates/gypaete-agents/src/lib.rs`
  (`Agent::dismissed`, `Agent::told_at_turn`),
  `crates/gypaete-desktop/src/workspace/proposals.rs`.
