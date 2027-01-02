# ADR-0038: A request that is off topic goes to the agent that is on its subject

- Status: Accepted
- Date: 2026-12-24
- Amended: 2027-01-02, for [what cannot wait](#amended-what-cannot-wait)
- Refines: [ADR-0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md),
  which had every such request go to a new worktree,
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md) and
  [ADR-0039](0039-tasks-in-the-background-keep-an-agent-at-work.md)

**In short.** An agent that is asked for something off topic runs `gypaete
propose`. It answers with the agents and the worktrees that are there, what
each is about, and how to pass the request on, in this order: to the agent
that is on that subject, which is given it without a click; to one that the
user is proposed to start in the worktree on that subject, when it has none;
to one in a new worktree. The daemon holds a request for an agent that works,
and writes it once that agent is at rest. The window shows it on both sides,
and the user can withdraw it until it is written.

## Context

With ADR-0031 every request that is off topic becomes a proposal of a new
worktree. When another worktree is on that subject already, two agents then
change the same code, and somebody resolves the conflicts.

On 2026-12-24 an agent passed such a request on to the session of another
worktree, with a tool of Claude Code that it found by itself. The owner asked
for exactly that, every time, and that an agent be proposed in the worktree
when it has none. Nothing in Gypaete asked for it, other agents have no such
tool, and the window showed nothing of it.

What constrains it:

- What is told at the start of a conversation is paid for by all of them, and
  the worktrees that are there change while a conversation goes on.
- ADR-0032 refuses to keep a message for an agent that works, for comments:
  the lines they are about may have changed by then. ADR-0033 since has a way
  to hold one until the agent can take it, without mixing it with what the
  user types.

## Decision

**The agent judges the subject, and is not told how without looking.** What
it is told at the start is when to pass a request on, and to run `gypaete
propose`, also when the user speaks of something it does not find. How is only
said by the answer of that command, after the list: for each agent of the
repository, what it calls its conversation and what it said last; for each
worktree, what was said to be ready there. Each line ends with the option to
give: `--to <session>`, `--in <worktree>`; `--name <name>` is for when none is
on the subject.

**To an agent, it goes by itself.** The owner chose this over a click:
nothing is started, and the request is the user's. The words are those of the
agent that passes it on. The line that asks says so, and where it was asked,
and the rest is pasted after it, which Claude Code tells its model apart from
what its user typed. It also says not to pass it on again, so that no request
goes round.

**An agent that works gets it afterwards**, unless it
[cannot wait](#amended-what-cannot-wait). The module that writes the
updates of ADR-0033 holds it, with the same conditions: the agent is at rest,
and its line is empty. One whose session is stopped gets it once it is
started again, which only the user does.

**Tasks in the background do not hold it.** An agent between two turns is
*working* for as long as one runs (ADR-0039), which is without end for a
server it did not mark as one: a request would never be given. ADR-0039 has
what Gypaete writes by itself wait for the real end. A request is the user's,
and is given when their comments would be (ADR-0032).

**Without an agent there, one is proposed there.** It is a proposal as in
ADR-0031, which names a worktree: "Start" starts the agent in it as it is.
The daemon refuses it for a worktree that has an agent, and says which
session to give it to.

**It is shown on both sides.** Where it comes from, between the tabs and the
terminal: to which worktree it goes, why it is not given yet, then that it
was, until the user dismisses it. Where it goes: the same, until it is
written, as the terminal shows it then. The whole message can be read, "Show"
leads to the other agent, and "Withdraw" takes it back until it is written.
One whose agent was closed first reached nobody, and says so on the line of
the worktree it comes from too.

**The daemon holds all of it in memory**, five for one session at most.

## Consequences

- Tried on 2026-12-24 with Claude Code 2.1.347 (Haiku 5.5), on a throwaway
  repository with two worktrees, the command being allowed beforehand. An
  agent handed a request over to the other one, which was at work, was given
  it once done, and did it. With no agent left there, the next request became
  a proposal in that worktree, and one on a subject of nobody a proposal of a
  new one. Two follow-ups were done where they were asked. This took three
  wordings of what is told at the start: with the first, an agent that did
  not find what the user spoke of asked them instead of looking, and with a
  later one it added a license file where it was.
- Tried the same day: an agent of the same kind that had ended its turn with a
  command in the background was given a request, and did it, while that
  command ran and it was shown *working*.
- An agent that passes a second request on can go by the list it read for the
  first. The daemon refuses a session or a worktree that is gone, and a
  worktree that has an agent. A worktree that came since is missed.
- An agent that takes the wrong one for the subject gives it a request that
  is not for it. The user sees where it went, and the agent that gets it is
  told to say so.
- What the conversations are told at their start is about as long as before.
  One that passes something on reads the list, some tens of words for each
  worktree, and makes one more call.
- A request that waits is lost when the daemon restarts. It is still in the
  conversation it comes from.
- A worktree can be merged, and its sessions closed, while a request waits
  for its agent. The request is then said to be lost where it comes from.
- An agent that waits for its tests in the background can be given a request
  before they end, and change what they run on. It knows that they run.
- That it was written does not tell that the agent took it, as in ADR-0033.
- Only Claude Code can be handed a request. For a worktree with another agent
  the list says to tell the user. Codex can pass one on, which was not tried.
- Agents that run since before are told what ADR-0031 had them told. What
  they type still works, and proposes a new worktree.

## Alternatives considered

- **A click for each request that is handed over.** No mistake would go
  through. The owner put it aside: what they liked is that nothing had to be
  done.
- **The list in what is told at the start.** One call less. It is paid for by
  every conversation, and wrong as soon as a worktree comes or goes.
- **Only telling agents to look first**, with the way to propose told as
  before. One that does not look would not be noticed.
- **The daemon, or a model it asks, finds who is on the subject.** It would
  be judged with less than what the agent has read, and cost another call.
- **The tool of Claude Code that sends messages between sessions.** It is
  there already. It gives the message in the middle of a turn, only exists
  for Claude Code, and Gypaete neither sees nor shows what goes through it.
- **Refusing while the agent works**, as for comments. The user would have to
  come back for it, which is when things are forgotten.

## Amended: what cannot wait

On 2027-01-02 the owner decided that an agent may give another one a message
at once, and ask it to stop cleanly. With `gypaete propose --to <session>
--now`, an agent at work is given the request after the step it is at, and not
once it is at rest. It is for what changes the direction of its work, or asks
it to end there. Nothing is typed in its terminal: the hook that follows its
tools is answered with the message.

An agent at rest is given it as any other request. Stopping an agent by force,
closing its session and deleting its worktree stay with the user.

## References

- `crates/gypaete-cli/src/elsewhere.rs`,
  `crates/gypaete-daemon/src/handovers.rs` and `messages.rs`
