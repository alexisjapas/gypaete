# ADR-0068: A worktree that waits for an answer never goes by itself

- Status: Accepted
- Date: 2026-12-26
- Refines: [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md),
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md),
  [ADR-0056](0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md),
  [ADR-0064](0064-merge-waits-for-the-review-at-work-unless-asked-not-to.md)

## Context

An agent can ask the owner something and say that its work is ready in the
same turn. On 2026-12-26 the owner merged a worktree while a question of its
agent was unanswered. The line of the list said "asks", but the header above
the terminal said "ready to merge", the notification "is done", and the
question of the merge named what was open in the middle of its text.

Three things also move the main branch without the owner looking at each
worktree: the end of the tests of a merge together (ADR-0044), the rounds
that follow it (ADR-0056), and "Merge once reviewed" (ADR-0064). None looked
at what was asked.

## Decision

**A worktree whose agent has not had an answer is "ready, but waits for your
answer", and Gypaete never merges it unless the owner agreed to it knowing of
that question.** They can always merge it on purpose.

- **What counts.** A question that is open, or whose answer has not reached
  the agent yet: the answer may change the work. It counts by its repository
  and worktree, so also when the session that asked was closed. One that was
  put away, withdrawn, replaced or answered counts no more. The main working
  tree has none of this: it is not merged.
- **What is shown.** The line, the header and the notification say it, and
  the header leads to the question. In the question of the merge it is the
  first thing said, by itself, in gold.
- **Merging together.** Such a worktree is listed, unticked, with what it
  asks, and is not counted by the button. Ticked, it goes. One that asks
  while the list is open is unticked.
- **The daemon decides.** The window sends the numbers of the questions the
  owner knows of. A merge that would pass over another one is refused.
- **Asked during the tests.** The merge stops once they passed, says who
  asked what, and waits for "Merge". When the agent has had the answer by
  then, or the question was put away, withdrawn or replaced, the merge goes on
  without the owner: they chose so on 2026-12-26. The page of the merge
  shows, in gold, what still waits for an answer.
- **In a later round**, a worktree that asks something new stays, with the
  reason on its line. While an answer is on its way to its agent, the set
  waits.
- **"Merge once reviewed"** cannot be agreed to while something is
  unanswered, and a question asked since spends the agreement.
- **The agent is told** by `gypaete ready` that its question is still open,
  and to take the word back if the work depends on it. Nothing is refused: a
  question may be about something else.
- **The dry run** never counts such a worktree as one that could have gone
  without the owner.

## Consequences

- The owner is asked once more when an agent asks during the tests, even if
  the question has nothing to do with what is merged. Gypaete cannot tell.
- When the owner answered during the tests, what is merged is what was tested,
  from before the answer. What the agent commits for it comes after: its
  worktree then stays.
- A question left open for long keeps its worktree out of the sets until it
  is answered, put away, or ticked.
- A merge that stopped stays stopped when the question is then put away: the
  owner still clicks "Merge".
- A window older than its daemon sends no numbers: its merges together of
  such a worktree are refused, with the reason. A daemon older than its
  window ignores them, and merges as before.
- Merges together are of one computer (ADR-0044). A worktree of another
  computer says the same on its line, its header and in its question, and its
  own daemon holds the rest.

## Alternatives considered

- **Refuse `gypaete ready` while a question is open.** Nothing could be
  missed. Work that does not depend on the answer would wait for nothing.
- **Forbid the merge until the question is answered or put away.** Safer. The
  owner chose to be able to merge on purpose.
- **Have the agent say which questions its work depends on.** Fewer stops. It
  is one more thing an agent can get wrong, on the very point where the owner
  was misled.
- **Leave the worktree out and merge the rest** when it asks during the tests.
  The others would not wait. What was tested is all of them together, so the
  tests would have to run again on another set, without the owner knowing why
  one is missing.

- **Stop also when the question was answered before the tests ended**, which
  this record recommended at first, as what was tested may not be what the
  answer asks for. The owner chose to go on: they answered.

## References

- `crates/gypaete-daemon/src/questions.rs` (`that_stops`),
  `crates/gypaete-daemon/src/registry/together.rs`,
  `crates/gypaete-desktop/src/workspace/questions.rs`
  (`merged_without_answer`).
