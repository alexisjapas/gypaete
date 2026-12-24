# ADR-0031: An agent proposes a session of its own for what is off topic, the user starts it

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0010](0010-worktree-model.md),
  [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md),
  [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)

## Context

A task has a worktree, a branch and an agent. The user has one line to type
in, that of the agent they are talking to, and thinks of other things there:
"ah, I would also like…". An agent that starts on it mixes two changes in one
branch, which are then read and merged together, and fills its context with
what the first task does not need. The user can open a new worktree and say
it again there, and mostly does not.

The owner asked on 2026-12-23 that the agent propose it, with these limits:
not for anything and everything, but each time the request is really off
topic, which is when the new agent needs no more context than what the user
said; always from the main branch, since a worktree can be merged and gone
meanwhile; and without taking the place of the subagents each agent starts in
its own way, for its own work.

## Decision

**An agent proposes with `gypaete propose --name <name> "<what it is
about>"`**, typed in its session, with the first message of the new agent on
the standard input. `--model` names another model than the default one. It
returns at once: the agent does not wait for the answer.

**Only the user starts it**, by a click in the window. The window shows what
is proposed between the tabs and the terminal, in the place where the agent
that proposed it is, with the whole message to read. It takes no key, so that
what is typed for the terminal answers nothing. Elsewhere, the line of the
place says so, and the desktop is notified as when an agent waits. "Start"
leaves on the screen what was there: the new worktree appears in the list.

**It starts from what the main working tree has checked out**, in a new
worktree, always: when the name is taken, it gets a number. Nothing links it
to the worktree it was proposed from.

**The agent is the one that proposed**, when it is Claude Code or Codex, and
otherwise the one the user prefers, if it is one of those two: they are the
ones Gypaete knows how to give a first message. That message is one argument
after `--`, so that none of it is read as an option.

**Gypaete tells agents when to do it**, in the answer of the `SessionStart`
hook that already tells them of `gypaete ready`, in every working tree of a
repository it knows. Both have to be true: the request is unrelated to what
the conversation is about, and someone who read none of it could start from
the request alone. The text says what does not count: a part, a follow-up or
a correction, a question answered in passing, the first request of a
conversation, what needs work that is not merged, and what the user wants
done here. It says that subagents are used as always.

**The daemon holds the proposals in memory**, five for one session at most,
for as long as that session runs. One that is proposed again under the same
name takes the place of the first.

## Consequences

- The model of each conversation in a repository reads some two hundred and
  fifty words more, in the main working tree too, where it was told nothing.
- Whether a request is off topic is judged by a model, from words. In one try
  with Claude Code 2.1.347 on a throwaway repository, it did what was asked,
  then a follow-up, in the same conversation, and proposed a session for a
  third request that had nothing to do with them.
- What was proposed and not answered is lost when the daemon restarts or the
  session stops. It is still in the conversation of the agent, which can be
  asked to propose it again.
- OpenCode and Vibe are told nothing: Gypaete has no hook there. The
  `AGENTS.md` of a repository can tell them of the command.
- In its default sandbox Codex cannot connect to the socket of the daemon,
  as for `gypaete ready`: the user has to allow the command. An agent may
  also ask its user before it runs it.

## Alternatives considered

- **The instruction in `AGENTS.md`.** It would be written again in each
  repository, read by people who do not use Gypaete, and name a program that
  is not always there. A repository or a user can still refine there what
  counts as off topic: what they say comes first.
- **A dialog over the window.** It would interrupt what is being read, and
  could be answered by a key meant for the terminal.
- **The agent starts the session itself.** `gypaete new` can already do that.
  It is not what agents are told to do: worktrees and tokens would be spent
  without the user having asked.
- **Start from the branch of the worktree.** The two would then have to be
  merged in order. What needs that work belongs in that worktree.
- **Keep proposals on disk.** They are answered within minutes, or forgotten.

## References

- [Claude Code hooks](https://code.claude.com/docs/en/hooks), for
  `SessionStart` and `additionalContext`
