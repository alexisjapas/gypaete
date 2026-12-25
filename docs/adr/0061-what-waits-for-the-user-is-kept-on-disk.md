# ADR-0061: What agents propose and hand over is kept on disk until it is answered

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md),
  [ADR-0038](0038-a-request-goes-to-the-agent-on-its-subject.md),
  [ADR-0047](0047-an-agent-is-told-that-its-proposal-was-dismissed.md)

## Context

ADR-0031 keeps proposals in the memory of the daemon, and rejected keeping
them on disk because "they are answered within minutes, or forgotten".
ADR-0038 and ADR-0047 do the same for requests handed over to another agent
and not written yet, and for what an agent is to be told of a proposal the
user dismissed.

On 2026-12-25 the owner restarted Gypaete to get a new build, as they are
told to, and lost a proposal they had not answered yet. They asked that a
proposal stay until they start it or dismiss it. That restart is not rare:
each new build asks for one, and quitting stops every session.

What loses what, today:

- The daemon restarts: every proposal, every request not written yet, every
  dismissal the agent was not told of.
- The session it came from stops, which quitting Gypaete and restarting the
  computer do too: its proposals, and what its agent was to be told. A
  stopped session keeps its identifier, and its agent its conversation.
- The session it came from is closed, which merging its worktree does: its
  proposals. A request it handed over is still given.

`questions.json` already keeps what agents ask, beside `sessions.json`, and
`asked.json` what the user typed.

## Decision

**Proposals, requests handed over and dismissals not told yet are kept on
disk**, in `proposals.json` and `handovers.json` beside `sessions.json`,
written by a thread of their own on each change, as `asked.json` is. A file
that cannot be read is put aside, not written over.

**A daemon that starts holds again what was held**: the requests not written
yet wait for their agent again, and the dismissals with a reason are written
to it once it is at rest. Identifiers go on from the highest that was kept.

**A session that stops keeps its proposals.** They are shown where it is,
stopped, and can be started or dismissed there. What its agent is to be told
of a dismissal waits until it runs again, as a request handed over does.

**A session that is closed hands its proposals over to the main working tree
of its repository**, where they are shown until they are answered. Nobody is
told of a dismissal then: the agent that proposed it is gone. What it was to
be told is forgotten with it.

**Only what is gone is dropped when the daemon starts**: proposals of a
session that is neither running nor kept as stopped, with the same rule as
for closing. A proposal in a worktree that git no longer has is refused when
it is started, as before.

## Consequences

- What the user did not answer is there after a new build, after quitting,
  and after the computer restarted.
- Two more small files are written on each proposal, dismissal and step of a
  handover. A file holds at most five proposals and ten handovers a session.
- A proposal can wait for days. What it asks may be done by then, or no
  longer apply: the user reads it before starting it, and an agent started
  from main reads the code as it is.
- A proposal of a closed session is shown in a place it was not made in.
  Its line says which worktree it came from. The list of worktrees carries
  them, on the main working tree: a daemon of before sends none, and a
  window of before shows none.
- A request held through a restart is written after it, which ADR-0038 did
  not do: it is still the user's, and was not taken back.

## Alternatives considered

- **Keep them only through a restart of the daemon**, and forget them with a
  session that stops, as now. It is what was asked in so many words, but
  quitting Gypaete stops every session, and would lose them all the same.
- **Forget them when their session is closed.** Closing is done where they
  are shown, mostly. Not always: an agent that is left, and a worktree that is
  merged, close their sessions without the user looking at what waits there.
- **Keep them in `sessions.json`, with their session.** One file less, but
  that list is written on every change of a session, and a proposal of a
  closed session would have nowhere to go.
- **Keep them with the questions, in `questions.json`.** Its changes are
  answered once they are on disk, which a proposal does not need, and the
  panel of questions would have to tell them apart.

## References

- `crates/gypaete-daemon/src/proposals.rs`, `handovers.rs`, `asked.rs`,
  `questions.rs`
