# ADR-0043: What waits for the user is asked with a command, and kept in one panel

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md),
  [ADR-0036](0036-the-changes-are-beside-the-terminal.md) and
  [ADR-0038](0038-a-request-goes-to-the-agent-on-its-subject.md)

**In short.** An agent that needs a decision of the user runs `gypaete ask`,
with its questions, their choices, what it recommends and the context, and
ends its turn. A panel on the right of the terminal lists all that waits for
the user in a project: the questions, the documents to accept, and the points
they asked to follow. An answer reaches the agent as a message, once it is at
rest. The daemon writes all of it to disk before it says that it has it, and
nothing leaves the list without an answer, or the user putting it away.

## Context

Agents ask in the text of their conversation, or with a dialog of their own.
The owner runs several at once. What one asked is found again only by going
back to its terminal, and is gone with its worktree. On 2026-12-24 they said
that they fear losing questions and decisions between conversations, and were
answering them on a page made by hand, with choices, a recommendation and a
button to copy the answers.

What they chose that day:

- One panel for the questions of all agents. An agent does not wait, blocked:
  it ends its turn, and the answer reaches it as a message.
- What they have to review, decide or follow is in the same panel, by
  project: open questions, proposed ADRs, points they asked to follow.
- On drawings, a list of all that waits, above the detail of the one that is
  chosen. The panel opens by itself only in front of the terminal of the agent
  that asks.
- When they are asked to accept an ADR, they want its whole context.

What constrains it:

- What agents are told at the start is paid for by every conversation, and an
  agent that asks about everything is one that is not read any more.
- Proposals (ADR-0031), requests that are passed on (ADR-0038) and the line of
  updates (ADR-0033) are in memory, and lost when the daemon restarts. That is
  the loss the owner fears here.
- The daemon can write to an agent at rest whose line is empty, and only to
  Claude Code. That a message was written does not tell that it was taken.

## Decision

**An agent asks with a command that returns at once.** `gypaete ask "<title>"`
reads a text on its standard input: the context, then one to four questions,
each with why it is asked and two to five choices, of which one at most is
recommended.

```text
What the user needs to know to decide.

? One merge commit for each branch?
Why it is asked.
* Yes, only when several are merged together
- No, find another way
```

`*` marks the choice that is recommended. The user can always answer in their
own words, or add a note. The context has titles, paragraphs and lists, and
the window lays it out: always in the same way, and with nothing to clean up
afterwards.

**A document to accept is a question with a file.** `--read <file>` keeps the
text of that file with the question, as it was then, for it to be read in the
panel also once its worktree is gone. The context is still to be written: it
is what the user reads first, in their language. Gypaete knows nothing of
ADRs, and does not look for them.

**Points to follow are of a project, not of a session.** The user adds one in
the panel. An agent adds one with `gypaete follow "<point>"`, only when the
user asks for it. The user ticks it.

**The daemon keeps them on disk, before it answers.** `questions.json` is
beside the list of sessions of ADR-0023, written in the same way, by a thread
of its own. Here the reply waits for the write: an agent that is told that its
question was taken, and a window that shows an answer as sent, are told so once
it is on disk. When it cannot be written, both are told, and nothing is lost in
silence. What the user has chosen and not sent is kept by the window, as
comments are (ADR-0032).

**An answer is given as a request passed on is** (ADR-0038): held until the
agent is at rest and its line is empty, then written as a line that says what it
answers, and a paste with each question and its answer. The questions of one
command are answered together, so that no agent starts on half of them. Until
it is written, the user can take it back.

- *The daemon restarts*: what was not written is held again. If it ended
  between the writing and taking note of it, the agent is given the answer
  twice, rather than never. The message has the number of the question.
- *The agent does not start on it*: the panel says so once it was written, and
  offers to give it again.
- *Its session is stopped*: the answer waits, and the panel has the button that
  starts it.
- *Its session was closed, or its worktree removed*: the question stays. Its
  answer can be given to another agent of the project, which the user chooses,
  or copied. The question asked before a merge, a removal or a closing says how
  many of its questions are open.

**The user may answer in the terminal.** What `gypaete ask` prints tells the
agent to run `gypaete ask --answered <number> "<answer>"` then: the question
leaves the list, and the decision is kept.

**What is over is kept too**: the last hundred of a project, with their
answers, folded at the end of the list. Putting a question away without an
answer, from its menu, puts it there, and it can be brought back.

**The panel shares the right side with the changes**, one of the two at a time,
with the rules of ADR-0036. Its tab, "Questions", is in each place and has the
count of the project. It opens by itself when the agent whose terminal is on
the screen of the active window asks, if both fit and the changes are not open
there. The terminal keeps the keys. Otherwise only the count changes, in gold,
and the desktop is notified as when an agent waits. An agent with an open
question is shown as waiting, in the list and by the icon.

**The list tells who asks from who has finished.** The owner could not tell
them apart, and chose this on drawings on 2026-12-24, before it was coded. The
open eye, in gold, is for all that waits for them. The words say which:
"waiting" for an agent that cannot go on, "asks" for a question that is open.
What is ready can be reviewed meanwhile. The check is only for work that was
said to be ready with `gypaete ready`. A turn that ended without it has a dot
and "turn over", with the last words of the agent: it may have finished, or
have asked something in its text, and Gypaete does not guess which.

**Agents are told in a few lines when to ask**: for a decision that is the
user's, that neither the request nor the repository settles, and without which
the work would go another way; with a recommendation; all that is known to be
needed at once; instead of a dialog that waits. Not for what has a usual
answer, not to confirm or to report. The format is in `gypaete ask --help`. A
session has five open at most, and is told to do without beyond that.

**Claude Code first.** Any program of a session can ask. For an agent that
cannot be written to, the panel has "Copy the answer" in place of "Send". Only
Claude Code is told of the command at its start.

## Consequences

- A question outlives the conversation, the worktree and the daemon.
- An agent that asks stops there, or goes on with what does not depend on the
  answer. Its context is used again when the answer comes, perhaps hours later.
- Whether something deserves a question is judged by a model. The limit and the
  wording hold it back, and have to be tried and corrected with real agents.
- Every conversation in a repository reads some more words at its start. The
  aim is fewer than a hundred.
- An ADR that is written and not asked about is not in the list. The
  `AGENTS.md` of this repository has to say to ask.
- A question answered in the terminal stays open if the agent forgets to say
  so. The user can put it away.
- Questions and answers are on disk, readable by the user alone, for longer
  than the terminals they come from.
- Asking waits for a write to disk. Nothing that is typed waits for it.
- The questions are those of one daemon. With two computers the window has to
  put the lists together.
- One more kind of state in the daemon, in a file of our own, to move to a
  database with the others if there is one.

## Alternatives considered

- **A command that waits for the answer.** The agent would go on where it was,
  and nothing would have to be written in its terminal. It would wait for hours,
  past the time an agent gives to a command, and the answer would be lost with
  the daemon. The owner chose against it.
- **Taking the dialogs of Claude Code** with a hook, to show them in the panel.
  Agents ask with them without being told. It works for one agent only, and the
  dialog has neither the context nor a document.
- **A free page written by the agent**, as those the owner answers today. It can
  show anything. Each has another layout, costs more to write, and is a file to
  clean up.
- **An MCP server.** The agent would be given a typed tool. Its description is
  paid for by every conversation, and only some agents can use one.
- **JSON on the standard input.** Nothing of our own to parse. It is longer to
  write, and one quote out of place loses all of it.
- **Looking for ADRs that say "Proposed".** Nothing to ask. It ties Gypaete to
  one way of writing them, and says nothing of what to know before accepting.
- **In memory, as proposals are.** Simpler. It is the loss this is about.
- **All questions on one page, or one at a time.** Both were drawn. The first
  puts the points to follow out of sight, the second everything but one.
- **A mark of its own for a question**, a "?" at the end of the line, with the
  eye kept for an agent that is blocked. It was drawn too. There would be two
  signs to look for, for one thing to know: that the user is waited for.
- **Finding the questions in the text of an agent**, by a question mark or by
  asking a model. It would be wrong at times, and a mark that is wrong is not
  looked at any more.
- **Opening the panel whoever asks.** Nothing would be missed. It would shrink
  the terminal the user is typing in, for another agent.

## References

- `crates/gypaete-daemon/src/messages.rs`, `handovers.rs` and `records.rs`
