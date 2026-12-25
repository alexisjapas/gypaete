# ADR-0054: An agent keeps what it asks up to date

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md)
  and [ADR-0046](0046-a-question-is-shown-beside-the-agent-that-asks-it.md)

**In short.** An agent can take back a question it asked, with a reason, or
put a new one in its place, as long as the user has not answered it. What is
taken back or replaced leaves what waits for the user, and stays in what is
over, with why or with what took its place: it is not an answer of theirs. As
a turn ends, Gypaete reads again the files the open questions of that agent
came with; one that is no longer what was asked is said so to the agent, once,
and the question says so to the user.

## Context

On 2026-12-25 the agent of the worktree `two-computers` asked questions 13 to
16. The owner then said more of what they wanted, and it asked question 17,
whose title says "replaces question 16". Question 16 stayed open: `gypaete ask`
had `--read` and `--answered`, and nothing to take a question back. The owner
said: "I have things to read, I do not know exactly which. If the agent does
not tell me, I will read it. I should only have what is up to date to read."

It was worse with documents. `--read` keeps the text of a file as it was
(ADR-0043), so that it can be read once the worktree is gone. The agent wrote
ADR-0050 and ADR-0051 again in its worktree afterwards: questions 13 and 14
still showed the old text, which says the opposite of the new one in places,
and nothing said so. Accepting them would have accepted a text that no longer
existed.

What there was:

- A question asked again by the same session under the same title took the
  place of the one before, which was deleted: the history did not keep it.
- The window kept what was chosen and not sent of a question replaced that
  way, and showed the new one in its place without a word.
- The hook of Claude Code that ends a turn (`Stop`) reports to the daemon
  and waits for its answer. Its answer can make the turn go on, with a reason
  the model reads.

What constrains it:

- What an agent is told at its start is paid for by every conversation
  (ADR-0043): it is to be told this when it matters.
- No timer, and nothing that watches files (`AGENTS.md`).
- Taking a question back is not a decision of the user, and must not be kept
  as one.

## Decision

**An agent takes back what it asked** with `gypaete ask --withdraw <number>
"<why, in one line>"`, and **replaces it** with `gypaete ask --replaces
<number>`, which asks the new one as any question is asked. Asking again
under the same title replaces too. Both are refused for a question of another
session, and for one that is not open: once the user has answered, their
answer goes to the agent, which goes by it.

**What is taken back or replaced is over**, at a step of its own: "taken back
by its agent", with the reason, or "replaced by question 17". It leaves the
pill and the count. It stays among what is over, as an answered question
does, and opens there to be read. The question that replaces says, above its
title, which one it replaces, with a way to read it.

**What the user was writing is not lost**, and stays where it was written, as
the owner chose on drawings on 2026-12-25. When the question on the screen is
replaced, the panel goes to the new one, which starts empty and says above its
title which one it replaces, and that what they had begun stays with it. When
it is taken back, the panel goes on to the next question of that agent, or
closes, as for an answered question; if they had chosen or written something,
a line under the tabs says which question was taken back and why, with "Show
it". Either way, what they wrote is read on the old question, among what is
over.

**A document is read again as the turn of its agent ends.** The command keeps
where the file is, besides its text. When a turn of the session ends, the
daemon reads the files of its open questions, a few small files, and compares
them with what was asked. One that changed, or is gone:

- is said to Claude Code, by the answer of its `Stop` hook, which makes it go
  on: the file of question 13 changed since it was asked, ask again with
  `--replaces`, or take it back. It is said once for each question, so that
  the turn does not go on for ever;
- is marked on the question, for the user and for the agents that cannot be
  told: "changed since it was asked: what you read is the text it had then".

The text that is kept, and read, is still the one that was asked: it is what
the agent asked about.

**The agent is reminded when it asks.** What `gypaete ask` answers lists the
other questions of that session that are open, with their numbers and titles,
and says to take back those that are out of date. `gypaete ask --help` says
how. Nothing is added to what agents are told at their start.

**Claude Code first.** Any program of a session can take back and replace.
Only Claude Code is told of a document that changed; the mark on the question
is there for every agent.

## Consequences

- The user is to read only what is up to date, as long as the agent does what
  it is told. When it does not, the mark on the document still says so.
- A question that was taken back or replaced is kept with the others that are
  over, the last hundred of a project: more of them are kept than before.
- A turn that ends can go on once more, for the agent to replace a question.
  It is one more turn of the model, and is seen in its terminal.
- The daemon reads files at the end of each turn of a session that has open
  questions with documents: at most five, of 256 KiB at most each.
- A document changed outside a turn of its agent, in an editor, is seen at
  its next turn only.
- A file whose form only changed, its spaces at the end of lines, is said to
  have changed: the agent is told it may leave the question then.
- An older window shows those questions as at a step it does not know, and
  an older daemon refuses `--withdraw`.

## Alternatives considered

- **Reading the document when it is shown**, and showing the file as it is
  now. Nothing to tell the agent. The user would read a text the agent did not
  ask about, and nothing would be read once the worktree is gone.
- **Watching the files**, to tell at once. A watcher for each document of
  each question, for a change that comes from a turn of the agent nearly
  always. `AGENTS.md` forbids it.
- **Checking at each commit**, with a hook of git. An agent can change a file
  without committing, and the hooks of the repository are the user's.
- **Telling at the next turn**, as a dismissed proposal is (ADR-0047). Nothing
  makes the turn go on. The user would read the old text in the meantime,
  perhaps hours.
- **Telling the agent at its start** to keep its questions up to date. Paid
  for by every conversation, and forgotten by the time it matters.
- **The panel staying on a question taken back**, over, with what was
  written and a button to copy it. Nothing moves under the eyes of the user.
  The owner chose that the panel go on, with a line that says what went.
- **What was written going to the question that replaces**, its notes, and
  its choices where they are the same. Less to write again. The owner chose
  that the new question start empty: it may ask something else.
- **Deleting what is replaced**, as before. Simpler. The history would not
  say what was asked, and the user could not find the question they were
  reading.

## References

- `crates/gypaete-daemon/src/questions.rs`, `crates/gypaete-cli/src/ask.rs`
- `crates/gypaete-desktop/src/workspace/questions.rs` and `drafts.rs`
- The drawings: "Questions up to date", a page of the owner, 2026-12-25
