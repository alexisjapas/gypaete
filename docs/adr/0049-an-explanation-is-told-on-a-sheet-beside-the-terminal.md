# ADR-0049: An explanation is told on a sheet beside the terminal

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md)
  and [ADR-0046](0046-a-question-is-shown-beside-the-agent-that-asks-it.md)

**In short.** An agent that is asked for an explanation long enough to
deserve a page writes it with `gypaete tell`, in Markdown, and says in one
line of its terminal that it is beside. The sheet opens on the right of its
terminal, where a question opens, laid out with tables, lists and code, and
its text can be selected and copied. It waits for nothing: no gold, no
"waiting". The user answers in the terminal, as to any answer.

## Context

On 2026-12-25 the owner asked an agent whether it is normal that each
worktree compiles everything. The answer, a page with a table, went by in
the terminal and was lost in it: it is read in a monospaced font, its table
is drawn with dashes, and the next turn pushes it up. They asked for such an
answer to be put "on a sheet of its own, beside", in the place where
questions open, and not in an artifact, which is a page of another program.

What there is:

- `gypaete ask` (ADR-0043) and its panel beside the terminal of the agent
  (ADR-0046). The window lays out the context of a question: titles,
  paragraphs, lists, code and links. A table is shown as it was written, in
  a block of code. No text of the panel can be selected.
- What is asked is kept in `questions.json`, written before the agent is
  told that it is taken, with the last hundred of a project that are over.
- The right side shows one thing at a time. ADR-0046 says who gives way: the
  changes stay when a question comes, and the question waits behind its gold
  button; the question opens when the user goes to its agent.
- When an agent ends its turn, the window says "turn over" with its last
  words, and the icon tells of it (ADR-0045).

What constrains it:

- What agents are told at the start is paid for by every conversation, and
  an agent that writes a sheet for every answer is one whose sheets are not
  read any more. Reports of work and answers of two lines stay in the
  terminal.
- Nothing in this waits for the user. Gold, the pill and "waiting" are for
  what does (ADR-0043): a sheet that took them would make them say less.
- The owner fears losing what agents wrote between conversations.

## Decision

**An agent tells with a command that returns at once.** `gypaete tell
"<title>"` reads Markdown on its standard input, in the language the agent
speaks with the user, and answers with the number of the sheet once it is on
disk. A sheet the same session told under the same title is replaced: an
explanation that is corrected is not two. Its text is at most 64 KiB. The
format is in `gypaete tell --help`.

**When**: the user asked for an explanation, a comparison or a summary, and
it needs more than a few paragraphs, or a table or a list to be read.
Neither a report of the work that was done, nor a short answer, nor what is
asked: that is `ask`. The agent then ends its answer with one line that says
the sheet is beside, and does not write its text again. Claude Code is told
so at its start, in two sentences; the other agents later.

**It opens beside the terminal of its agent**, in the place of a question,
by the rules of ADR-0046: when the agent on the screen tells, and when the
user goes to an agent that has a sheet they have not seen. The terminal keeps
the keys. On another agent it is not there.

**It is not waited for.** The agent ends its turn as usual: its status, the
pill, the icon and the notifications are what they would be without it.
A sheet that was never on the screen of the active window is new; once it
was, it is read.

**It looks like a question**, as the owner chose on drawings on 2026-12-25
(variant A of three): the same panel, without gold. Its header says
"fix-tabs explains", with a page for a mark; under it, where it comes from,
its title and its text. In the bar above the terminal, "Sheet" is in plain
ink, beside "Changes", with a dot while a sheet of that agent is new. The
list of worktrees shows nothing more: the last words of the agent say that
it is beside. The other two variants were a page laid on the ground, with
its icon on the line of the agent, and a tab with the title of the sheet.

**It closes with its cross**, or with the button "Sheet" in the bar above the
terminal, which opens it again. That button is there while the agent on the
screen has sheets. It opens the last; "2 of 3" leads to the others of the
same agent. Closing it does not take it away, and it does not open by itself
again until the agent tells something new.

**It gives way as a question does, and to a question.** One thing is on the
side at a time:

- *The changes are open*: they stay, and the sheet waits behind its button.
- *The agent asks something too*: what waits for the user comes first. The
  question opens, and the sheet waits behind its button. Once the question
  goes, the sheet comes back if it was there before.
- *The user opens the sheet* while a question is open: the question waits
  behind its gold button, as it does behind the changes.
- *Several terminals on the screen*, or *too little room*: as for a question
  (ADR-0046).

**It is laid out for reading**: titles, paragraphs, lists, numbered or not,
tables, blocks of code, quotes, bold, italics, code in the text and links.
The text can be selected with the mouse and copied with Ctrl+C; "Copy" in
its menu copies all of it, in Markdown.

**The user answers in the terminal.** The sheet has no field and no button
that sends: what they type goes to the agent as any request does.

**It is kept as questions are**, in `questions.json`, written before the
agent is told that it is shown. While its session is there, it is found with
the button "Sheet". Once the session is closed or the worktree removed, it is
in the list of the pill, among what is over, and opens there to be read. Of
each project, the last hundred sheets are kept.

## Consequences

- An explanation is read in a font for reading, its tables as tables, and is
  there the day after, beside what the agent did.
- Whether an answer deserves a sheet is judged by a model. The wording holds
  it back, and has to be tried with real agents: too many sheets, and the
  owner reads none.
- Every conversation in a repository reads some forty words more at its
  start.
- A sheet is written by the agent, in Markdown: what it writes in the
  terminal and what is on the sheet can differ. The agent is told to write it
  once, on the sheet.
- The text of the side can now be selected, a code of our own, which the
  context of a question gets too.
- Tables are laid out by the window, with columns as wide as their text asks,
  and a table too wide for the side scrolls.
- One more kind of record in `questions.json`, read by the clients that know
  it. An older window does not show sheets.
- The window tests of the side, the guide and the architecture are to be
  written again.

## Alternatives considered

- **An artifact or a page in the browser.** It can show anything. It is
  another program, away from the terminal, and the owner asked for the panel.
- **A question without choices.** Nothing new to keep. It would wait for an
  answer, in gold, and the pill would count what waits for nothing.
- **The last answer of the agent, read in its transcript**, with a button
  "Read beside" under every turn. The agent would have nothing to do. It reads
  files of Claude Code whose format is not documented, every answer would be
  offered, and reports of work would be shown as explanations.
- **Opening the sheet whoever tells.** Nothing would be missed. It would
  shrink the terminal the user is typing in, for another agent (ADR-0046).
- **Keeping sheets with their session only.** Simpler. What is explained
  often outlives the worktree, and the owner fears losing it.
- **An MCP tool.** Typed, but its description is paid for by every
  conversation, and only some agents can use one (ADR-0043).

## References

- `crates/gypaete-daemon/src/questions.rs`, `crates/gypaete-cli/src/ask.rs`
- `crates/gypaete-desktop/src/prose.rs` and `workspace/questions/view.rs`
- The drawings: "Feuilles à côté du terminal", a page of the owner,
  2026-12-25
