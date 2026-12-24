# ADR-0044: Worktrees that go together are merged at once, after one test of the result

- Status: Proposed
- Date: 2026-12-24
- Refines: [ADR-0018](0018-git-is-the-record-of-worktrees.md),
  [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md) and
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)

## Context

Each merge makes the other ready worktrees late. Their agents then take the
main branch in, one after the other, run every test again, and wait for the
user in between (ADR-0033). On 2026-12-24 three branches were put together by
hand in a copy, tested once, and main was brought forward in one go. The owner
asked for Gypaete to do that, with a check for conflicts.

A study was made the same day, on the history of this repository and on
throwaway ones, with git 2.56.1:

- `git merge-tree --write-tree` merges two commits and touches no working
  tree. One pair takes 17 ms. It exists since git 2.38.
- 13 of the 17 times that an agent took main in, there was a conflict. Over
  three real moments of that day, 8 of 15 open branches could have gone
  together.
- 11 combinations without a conflict were compiled, and all compiled. Their
  tests were not run. No conflict does not mean that it works: two branches
  can each be right, and wrong together.

The owner chose, on drawings and the same day: a button of its own, a line of
the tree that shows which worktrees go, one question, a script that runs the
tests, and an agent that repairs when they fail.

## Decision

In short: **the user agrees once to a set of commits. Gypaete puts them
together apart, runs the script of the repository on the result, and brings
main forward to exactly what was tested.**

**What goes together.** Worktrees whose commit was said to be ready and was
reviewed, and that `merge-tree` combines one after the other, in the order of
the list, without a conflict. One that is only late can be among them, since
the result is what is tested. The answers are kept by pair of commits and
computed again when a commit changes, not on a clock.

**What is shown.** As soon as two go together, the line of the main working
tree has the button "Merge 2 together", and the tree is drawn green and thick
from there to each of them. One left out in favor of another says which one it
conflicts with. "Merge" on a line still merges that worktree alone, as ADR-0029
has it.

**One question** lists them, ticked, and those left out with the reason. It
says that main moves by itself if the tests succeed, that the worktrees are
removed, and that nothing is pushed. Each commit is named in the request, as
in ADR-0029.

**One merge commit for each branch**, made with `git commit-tree`, under the
name of the user and signed if they sign. ADR-0029 has none, because a merge
commit was not what had been tested. Here it is. The history then has one line
for each task, and one task can be reverted. A worktree merged alone still
makes no commit.

**A folder apart.** The result is checked out in a worktree of its own, on no
branch, in the data directory of Gypaete. It is not listed as a task, and is
removed at the end with the teardown script. The main working tree is only
touched by the last step, a `git merge --ff-only`.

**The tests are the executable file `.gypaete/check`** of the main working
tree, next to `setup` and `teardown`, run in that folder. It is required:
without it nothing is merged together, and the window says why and offers to
have an agent write it. It runs in a session, so that what it prints is seen
and that it outlives the daemon. If it changes a file that git keeps, or
commits, what was tested is not what would be merged: it counts as a failure.

**While it lasts**, a line "Merging into main" is in the list. It has the
names of the worktrees up to three, and their number beyond. Its page says what
each brings, which step it is at, and has "Cancel".

**When the tests succeed**, main moves, the worktrees go as in ADR-0029, and
those left out join the line of ADR-0033 once, not once for each merge. A
worktree that got a commit meanwhile is merged at the commit that was agreed
to, and stays.

**When they fail**, main has not moved. The user can cancel, or ask an agent
to repair. It is started in the folder apart, with what the tests printed and
what each branch was for, and says that it is done with `gypaete ready`.
Gypaete then runs the script again itself:

- the agent committed nothing, as for a test that fails now and then: main
  moves if the tests succeed;
- it committed something: the user reviews that change, then merges.

**Main never moves by itself with something the user did not have in front of
them.**

**If main moves meanwhile**, the result is built and tested again, once, if
there is still no conflict. After that, or after a repair, the user is asked.

**What is under way is written on disk**: the commits, the step, and where
main was. A daemon that starts goes on from there. If the tests ended while
none ran, the merge is offered and not made.

**There is one at a time in a repository.** "Merge" on another line of it
waits, and so do the messages of ADR-0033.

**Later, not in this decision:** resolving conflicts in the folder apart. For
now a branch that conflicts stays out and its agent resolves it in its own
worktree. The study recommends a copy of the conversation of that agent for
it, which was not tried.

## Consequences

- Over the three moments of the study, 15 branches, the computation gives 7
  turns of agents instead of 12, 10 full tests instead of 12, and 10 times the
  user has to come instead of 15. It is computed, not observed. Most tests are
  only saved once conflicts are resolved in the folder apart.
- Gypaete knows how the tests of a repository are run, which ADR-0028 left
  out. Each repository has to write it. Here it would hold
  `nix flake check path:.`.
- The main branch has merge commits, for worktrees merged together only.
- Git 2.38 is the minimum, instead of 2.36.
- The folder apart builds from nothing: gigabytes for this repository, cleared
  at the end.
- What compiles, passes the tests and is still wrong is caught by nobody, as
  today. Two ADRs with one number are such a case, unless the script looks.
- The repair uses the subscription of the user, and is asked for by them each
  time. Only Claude Code does it at first.
- A machine that stops while main moves can leave files half new, as today.
  Where main was is known, so that it can be said.

## Alternatives considered

- **An agent in the main working tree that resolves conflicts**, the first
  idea of the owner. Nothing new to show. The main branch is half merged
  while it works, and it does not know what each change was for (ADR-0028).
- **"Merge" that offers the others too**, in place of a second button. One
  button less, and the owner wants "Merge" to mean that line alone.
- **"Run again" when the tests fail.** Enough for a test that fails now and
  then. The user has to guess whether it is one.
- **Repairing without being asked.** One click less. It starts work, and
  spends, for a failure that may be better answered by taking a branch out.
- **An agent that runs the tests.** Nothing to write in the repository. It
  costs a turn, and can run something else each time or report it wrongly.
- **No tests**, since each branch had its own. Quick, and nobody would have
  tried what is merged.
- **One merge commit for all**, an octopus. No branch can be reverted alone.
- **Rebasing the branches one on the other.** No merge commit. Their commits
  are no longer those that were reviewed, and `git branch --delete` refuses.
- **A queue that merges by itself.** Main would move without the user.
- **Looking for the branch at fault by halves.** Made for dozens of changes:
  with two to four, an agent that reads the error is quicker.

## References

- [`git merge-tree`](https://git-scm.com/docs/git-merge-tree)
- [Release notes of git 2.38](https://github.com/git/git/blob/master/Documentation/RelNotes/2.38.0.adoc)
- [bors-ng](https://github.com/bors-ng/bors-ng), which also tests the result
  apart and then brings the main branch forward to it
