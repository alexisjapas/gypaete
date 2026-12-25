# ADR-0063: The most worktrees go together, and those that all conflict go one after the other

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md) and
  [ADR-0056](0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md)

## Context

On 2026-12-25 three worktrees of this repository were ready: in the order of
the list, review-in-words-step-1, zoom and proposal-in-its-tile. Each merged
into main without a conflict, zoom and proposal-in-its-tile went together,
and the first conflicted with each of the two others. ADR-0044 takes them
"one after the other, in the order of the list": the first was kept, the two
others left out, and there was no button, as it needs two. A set of two
existed and nothing was offered. Dragging the first below the others would
have made the button appear. Nothing on the list said why it was missing:
the line of one left out said what it conflicts with only when a button was
there.

The owner asked the same day for the set to be the largest one, and for a
button when every pair conflicts, which ADR-0056 can carry: the first is
merged, then the agents of the others resolve and go next.

What a choice costs, with `n` that are ready: each is tried on main (`n`
runs of `git merge-tree`), then each pair (`n(n-1)/2`). For ten, 55 runs: 337
ms in a small throwaway repository with git 2.56.1, and about a second at the
17 ms a pair that ADR-0044 measured here. The answers are kept by pair of
commits, so a choice asked again costs nothing, and one commit that changes
costs `n` runs more. Going through the sets themselves takes no time beside
that up to 16.

## Decision

**What goes together is the largest set** of those that are ready that
`merge-tree` combines one after the other without a conflict. Of sets as
large, it is the one whose first worktrees come first in the list. They are
still merged in the order of the list. Three that conflict only together,
where no two do, are found when their set is merged, and the next set is
tried. Above 16 that are ready, the list is taken in order as before. The
same choice is made for the boxes the user leaves ticked in the question,
and for each later round of ADR-0056.

**The line of one left out says what it conflicts with**, the main branch, a
worktree that goes, or all of them together, whether a button is there or
not.

**When no two go together** but the first that goes with main can be merged
and at least one other is ready, the line of the main working tree has the
button "Merge 3 one after the other". Its question says, in these words or
close to them: "These conflict with each other and cannot be merged at once.
review-in-words-step-1 is merged first. Then the agents of the others take it
in, resolve the conflict and run their tests, and each is merged once the
check passes, without you coming back." The box of ADR-0056 is ticked as
always; unticked, only the first is merged, as "Merge" on its line does.
Without `.gypaete/check` the question offers to have it written, as it does
for a set.

ADR-0056 goes for two rounds at most: three that all conflict go in turn, one
by round. The question says that one beyond them stays ready, or late, as
usual.

## Consequences

- The order of the list no longer hides a set. It still decides between sets
  as large, and the order of the merge commits.
- A choice costs a run of `merge-tree` for each pair instead of one for each
  worktree: a second for ten, the first time.
- The worktree left out can be above those that go: a `Conflict` names those
  that go, before or after it.
- The new button merges one worktree at first. The user agrees once to a
  chain whose next steps are resolutions they will not have in front of them,
  within the bounds of ADR-0056.

## Alternatives considered

- **The order of the list, and a line that says why.** Nothing to compute.
  The user has to guess that dragging fixes it.
- **Every order of merging, not only that of the list.** Conflicts between
  two do not depend on it; trying orders would cost runs for the rare three
  that conflict together.
- **Leaving out first the one that conflicts with the most.** Cheaper to go
  through, and not always the largest set. With ten, the exact choice takes
  no time beside git.
- **No button when every pair conflicts.** The user merges the first from its
  line; the others are late, their agents are asked one at a time (ADR-0033),
  and the user comes back for each.

## References

- [`git merge-tree`](https://git-scm.com/docs/git-merge-tree)
