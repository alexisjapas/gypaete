# ADR-0033: After a merge, the agents of those it made late are asked to take it in, one at a time

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0018](0018-git-is-the-record-of-worktrees.md),
  [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)

## Context

A worktree is ready when it has all that the main working tree has. When
several are, merging one makes the others late: the user has to go to each
agent and ask it to take the main branch in, resolve the conflicts, run the
tests and say again that it is ready. Asked all at once, they would do most
of it for nothing: the next merge makes them late again.

The owner asked for Gypaete to do the asking, with these limits: one
worktree at a time, in an order that can be seen; every merge stays a click
of the user; and the message never cuts work short, answers a question of
the agent, or mixes with what the user is typing.

There is no way to hand Claude Code a message from outside of its terminal
while it runs: what reaches it is typed there. Its hooks say when it is at
rest. They do not say that a dialog is open, nor that the user has begun to
type.

## Decision

In short: **a merge puts the worktrees it made late in a line, in the order
of the list. The daemon writes to the agent of the first one, in its
terminal, once that agent is at rest and its line is empty. The next one has
its turn when that one is merged, which only the user does. Whatever stands
in the way is said, with what can be done, and nothing is started for it.**

**What joins the line.** After a merge made through Gypaete, each worktree
of the repository that is still what was said to be ready, and that is late.
One that nobody said was ready is left alone. The user can also ask for one
that is late, from its menu: it goes first if no agent is at it, and has its
turn otherwise.

**The order** is that in which the worktrees are listed. The first one keeps
its place until it is merged, removed or left out, so that work that was
asked for is not made late by another. Once it is ready again it is for the
user to merge; if the main branch moves meanwhile, its agent is asked again.

**Who is asked** is the session that said the worktree was ready, or else the
last one there that runs an agent that can be asked. A stopped one is not
started: the window says so and has the button for it, and the agent is
asked once it runs.

**The message** says what moved, and asks the agent to merge that branch into
its own, resolve the conflicts, run the tests, commit, and run `gypaete
ready`; not to merge into the main branch nor to remove the worktree; and
that it answers nothing the agent had asked.

**When it is written.** Its hooks say that the agent is at rest, nothing the
user has just sent waits for its turn to begin, and its terminal shows its
line, empty. That last one is read on the screen, which
[ADR-0017](0017-agent-status-from-hooks-given-at-launch.md) rules out for
the status of an agent. It is used here for the one thing no hook says, and
only to hold a message back: a Claude Code that draws its line in another way
is not written to, and the window says why. The message is one paste and its
Enter in one write, so that no key of the user comes in between. The daemon
follows that screen as a client would, only while a message waits for an
agent at rest, and nothing is asked on a clock.

**What is shown.** The line of each worktree says where it is: to update
after another, to update and what is waited for, taking in the main branch,
or not updated and why. Where the worktree is shown, a band between the tabs
and the terminal says it, with "Start its agent" or "Ask again" where that
helps, "Leave out", and "Stop all". An agent that ends its turn without the
worktree being ready stops the line there until the user says what next.

**Leaving out and stopping** interrupt no agent. A message that was not
written is dropped, and the worktrees that were in the line are not asked
after the next merges either, until they are said to be ready anew or the
user asks for them.

**All of it is in the daemon**, in two modules: one that writes a message to
an agent when it can be taken, and knows nothing of worktrees, for others to
use; and one that keeps the lines, in memory.

## Consequences

- Tried on 2026-12-24 with Claude Code 2.1.347 (Haiku 5.5), on a throwaway
  repository with three worktrees that change the same line. Each of the two
  merges had the next agent asked; the message arrived whole and was sent,
  each agent resolved its conflict, ran the tests and said that it was ready,
  and the line went to its end. A sentence being typed held the message until
  it was erased, and so did the open choice of a model. An agent that was
  stopped was asked once it had been started again; it then waited for a
  permission, and that try was ended there.
- An agent whose commands are not allowed beforehand waits for the user in
  the middle of the update, as for any other work.
- Agents are given work the user did not type. It is the work the user
  already gives by hand, for worktrees they said, or let their agent say,
  were ready; it uses their subscription.
- A line is lost when the daemon restarts. The marks are kept, so asking for
  one from its menu, or the next merge, makes it again.
- Only Claude Code can be asked. A worktree with another agent stops the line
  and says so.
- A merge made with git, outside of Gypaete, starts no line.
- What the screen of Claude Code shows is now relied on in one place. Its
  tests hold what was seen with 2.1.347.
- A key pressed in the few milliseconds before the message is written, and
  not drawn yet, would end up before it on the line. Everything else that is
  typed holds it back.

## Alternatives considered

- **Asking all of them at each merge.** Simpler, and the work of all but one
  is to be done again.
- **Merging main into the worktree from the daemon, and asking the agent only
  when it conflicts.** Quicker when nothing conflicts, but the tests still
  have to be run, by someone who can read what they say, and the daemon would
  write in a worktree under its agent.
- **A hook that hands the message over**, as an answer to `Stop`. It would
  need nothing of the screen, but an agent that is at rest runs no hook, and
  being at rest is the usual case here.
- **Going by the hooks and by what was typed**, without the screen. A line
  emptied with the keys of the agent, a request it suggests, a dialog: what
  it shows cannot be told from the keys alone.
- **Interrupting, or queueing the message in the agent while it works.** The
  owner ruled the first out. The second mixes two requests in one turn.
- **Keeping the line on disk.** Little is lost without it, and a daemon that
  starts would write to agents for a merge made long before.

## References

- `crates/gypaete-daemon/src/messages.rs` and `updates.rs`,
  `crates/gypaete-agents/src/prompt.rs`
