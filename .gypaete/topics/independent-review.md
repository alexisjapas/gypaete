# A review by an agent that did not write the change

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Review

A mistake that the author of a change does not see is found before the merge,
without asking the user to read code.

## Steps

- [x] The first review, its points sent back to the author
- [ ] Tried on ten worktrees that are ready here
- [ ] The resolutions of conflicts and the repairs reviewed too
- [ ] What could be merged without the user, said and not done
- [ ] The model chosen in the settings

## What is left

Authors other than Claude Code. The decision and what is measured on the ten
worktrees are in
[ADR-0058](../../docs/adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md).

## To try

### Read what the second agent found

- Open: A worktree of this project that an agent has just said is ready.
- Do: Wait for the review to end, read what it says, and merge. Do it for ten worktrees.
- Expect: Each review ends by itself, the points it blocks for are real mistakes, and its author corrects them without you.
