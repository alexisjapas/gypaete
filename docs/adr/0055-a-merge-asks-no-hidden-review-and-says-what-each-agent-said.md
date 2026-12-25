# ADR-0055: A merge asks for no hidden review, and says what each agent said

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md) and
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md)

## Context

ADR-0029 has "Merge" come only after the last words of the agent were on the
screen, and ADR-0032 only after the changes of the commit that is ready were
opened. ADR-0044 takes up the same rule for those merged together: a worktree
that was not "reviewed" is not counted, so "Merge 2 together" appears only
once at least two of them were opened, one by one.

On 2026-12-25 five worktrees were ready and the owner saw no button "Merge
together". Nothing on the screen said why: those not opened were left out
without a word on their line, and the question, once it showed, had them
unticked with "review it first". The owner does not read the code any more.
They have said that merging in sets is to be the usual way, that one at a time
stays possible, and that they want to have to come in less and less.

What the window knows of each worktree: the words its agent gave with
`gypaete ready`, whether the last words of each agent there were on the
screen, and whether its changes were opened at the commit that is ready.

## Decision

**What counts is that a worktree is ready and that no agent is at work
there.** Being opened and being read are no longer conditions, neither for
the button "Merge N together" nor for a box of its question. "Merge N
together" appears as soon as two that are ready go together. One with
comments on its lines that were not sent is still left out, with that reason:
those are the user's own words, waiting.

**The question shows, for each worktree, what its agent said** with `gypaete
ready`, under its name as now, and beside it "Changes", which opens them, and
"Last words", which leads to the tab of its agent and has a gold dot while
they were not read. Both keep the question, so that the user comes back to
it. This is drawing A in the drawings of 2026-12-25.

**On the line of one worktree, "Merge" comes at once**, without "Review"
before it, and its question says the same as one row of the question above.
This is drawing X. "Changes" stays a tab of every worktree.

**What is kept:** the user agrees to each merge, and to the commit that is
named in it; the question still says what goes where, that main moves by
itself if the check passes, and that nothing is pushed.

## Consequences

- A set of five ready worktrees takes one click and one Enter, instead of ten
  openings and as many readings first.
- ADR-0029 said that nothing reaches main without the words of the agent on
  the screen of the user. Now they are in the question, in the agent's own
  summary, and its last message is one click away, marked while unread:
  someone who does not look at it merges on the word of the agent and on the
  check. ADR-0032 said that nothing reaches main without its changes opened:
  that is no longer so.
- The window no longer needs to remember what was reviewed to offer a merge.
  It keeps it for the strip of the changes and for what an agent repaired
  (ADR-0044), which still waits to be reviewed: that is code nobody asked for.
- The film of the README where a worktree is done goes through "Review": it is
  to be made again.

## Alternatives considered

- **Drawing B: the first lines of the last message of each agent, written in
  the question.** Nothing to open, and what the agent said last is in front
  of the user. The question grows with each worktree and with each long
  answer, and the summary of `gypaete ready` is already what the agent chose
  to say of its work.
- **Drawing Y: keeping "Review" then "Merge" on a line**, and changing only
  the merge together. One gesture each still costs as much as before, for the
  way the owner said is the less usual one.
- **Keeping review as a condition, but saying it on the line** ("open it to
  merge it with the others"). It is no longer hidden, and still a step per
  worktree for code the owner does not read.
- **A setting.** Someone who reads the code may want the old way. There is
  one user so far; it can come with a second.

## References

- Drawings: <https://claude.ai/artifact/M2qyy9jDrwhgygq7evNpN4>, light and
  dark, made on 2026-12-25.
