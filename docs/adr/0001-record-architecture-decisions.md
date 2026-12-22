# ADR-0001: Record architecture decisions

- Status: Accepted
- Date: 2026-12-22

## Context

Gypaete is an open-source project built by one person working with coding
agents, and it is also meant as a place to practice sound engineering. The
initial design was worked out in conversations: requirements, a comparison with
existing tools, a choice of stack. Conversations are not durable. A future
contributor, a future agent session, or the owner in six months needs to know
not only what was decided but why, and which options were already examined.

Several of the decisions are hard to reverse (process architecture, UI toolkit,
transport) and rest on facts about fast-moving external projects that will go
out of date.

## Decision

We record every structuring decision as an architecture decision record in
`docs/adr/`, one decision per file, numbered sequentially, following
`docs/adr/template.md`: context, decision, consequences, alternatives
considered.

An accepted record is not rewritten. A change of decision is a new record that
supersedes the old one.

A change that introduces or contradicts a structuring decision carries its
record in the same pull request.

## Consequences

- The reasoning is versioned with the code and reviewed like code.
- Agents working in the repository can read the rejected alternatives and avoid
  proposing them again without new information.
- Writing the alternatives down forces them to be stated fairly, which
  occasionally changes the decision.
- There is a small, recurring writing cost, and a risk of ceremony. The rule in
  `docs/adr/README.md` limits records to decisions that are expensive to
  reverse.
- The records describe decisions, not the current state of the code.
  `docs/architecture.md` is the document that must stay current.

## Alternatives considered

- **A single design document.** Easier to read end to end, and
  `docs/architecture.md` plays that role. But a living document loses the
  history of why something changed, and the rejected options get edited out.
- **Commit messages and pull request descriptions.** They already exist, but
  they are attached to changes, not to decisions, and are hard to find later.
- **A wiki or an external tool.** Not versioned with the code, not reviewed,
  and invisible to an agent working in a checkout.

## References

- Michael Nygard, [Documenting Architecture Decisions](https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions)
