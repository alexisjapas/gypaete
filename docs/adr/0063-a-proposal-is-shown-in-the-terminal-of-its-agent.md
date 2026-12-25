# ADR-0063: A proposal is shown in the terminal of its agent

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md)

## Context

ADR-0031 shows what an agent proposes "between the tabs and the terminal,
in the place where the agent that proposed it is". When a place had one
terminal on the screen, that was the same thing. Several terminals can share
the screen now, side by side or one above the other. What one agent proposed
then went across all of them: every terminal was made lower, the shell beside
the agent too, and nothing said which agent the proposal came from but its
words. The proposals of a tab that was not on the screen were shown as well,
over the terminal of another tab.

On 2026-12-25, with a shell, a terminal and an agent sharing the screen in
one worktree, the owner asked that a proposal be "only in the frame of the
agent that proposes it, and not across the whole session".

ADR-0061 hands the proposals of a session that is closed over to the main
working tree of its repository. Those have no terminal any more.

## Decision

**A proposal is drawn at the top of the terminal of the agent that made it,
as wide as that terminal.** That is the one terminal of the place when it is
shown alone, and its own tile when several share the screen. It takes half
of the height of that terminal at most, and scrolls beyond. Only that
terminal loses rows: the others keep all their room.

**A tab whose terminal is not on the screen says that its agent proposes
something**, with "proposes", or "proposes 2" for more than one, after its
name. Its proposal is shown once its terminal is. The line of the place says
it from elsewhere, as before.

**What a closed session proposed stays between the tabs and all the
terminals** of the main working tree: no terminal is its own.

The rest of ADR-0031 stands: the proposal takes no key, only a click starts
it, and the whole message can be read there.

## Consequences

- The tile of an agent that proposes something is lower than the one beside
  it, until the proposal is answered.
- In a narrow tile, the summary is cut to one line, the buttons go under it
  and under each other, and the button that starts it can be cut to
  "Start": the menu beside it still says the model and the effort. Little of
  the message is read there before it is scrolled.
- A proposal made by an agent whose tab is not shown is not seen until that
  tab is opened. Its tab says that it is there, and the line of the place
  does from elsewhere.
- The requests handed over (ADR-0038), what is said of a second agent in one
  folder, and what is said of a question that was taken back, also belong to
  one agent, and are still drawn across all the terminals. This record does
  not move them.

## Alternatives considered

- **Keep it across all the terminals, and say there which agent it comes
  from.** That shows which agent, but the shell beside the agent still gets
  lower.
- **Show the proposals of a tab that is not on the screen across the top, as
  before.** They would still cover the room of terminals that did not make
  them, which is what the owner asked to stop.
- **Lay it over the terminal rather than above it.** No row would change, but
  it would cover what the agent wrote last, most often the answer that tells
  of the proposal.

## References

- `crates/gypaete-desktop/src/workspace/proposals.rs`, `panes.rs`, `page.rs`
