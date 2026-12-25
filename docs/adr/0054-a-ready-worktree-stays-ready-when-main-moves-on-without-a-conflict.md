# ADR-0054: A ready worktree stays ready when main moves on without a conflict

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md) and
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md)

## Context

On 2026-12-25 five worktrees were ready. A small commit of documentation was
made on `main` with git, outside of Gypaete. All five were listed as "no
longer ready · 1 commit behind", lost "Review" and "Merge", and nobody was
told: ADR-0033 starts its line only after a merge made by Gypaete. None of
them conflicted with that commit. The owner had to go to each agent and ask
it to merge again.

ADR-0028 has a worktree ready only when it has every commit of the main
working tree, because ADR-0029 merged with `git merge --ff-only`: the result
had to be what the agent tested. ADR-0044 has since made another way to merge:
the branches are put together apart, `.gypaete/check` runs on the result, and
main moves to exactly what was tested. Being behind no longer prevents that.

The owner asked, the same day, for three things: a branch that is behind but
does not conflict stays ready, and is merged through that check, alone or with
others; its agent is asked only for a real conflict, never for being behind;
and `main` moved outside of Gypaete counts as a merge made by it, without a
clock.

## Decision

**Ready, behind, without a conflict.** At each listing, the daemon asks `git
merge-tree` whether what the main working tree has goes with the commit that
was said to be ready, when that one is behind. The answer is kept by pair of
commits, as for ADR-0044. `Readiness` says it with `goes_with_main`. The
worktree is then still ready, and its line says "ready to merge", with
"Review" and "Merge". It needs `.gypaete/check` in the main working tree:
without it nothing could test the result, and the worktree is behind as
before.

**Merging it alone goes through the check.** "Merge" on such a line sends the
request of ADR-0044 with that one worktree. The question says that main moved
on, that the two are tested together first, and that main only moves if the
tests pass. `MergeWorktree`, which only brings main forward, refuses a
worktree that is behind. One that has every commit of main is still merged as
ADR-0029 says.

**Its agent is asked only for a conflict.** The line of ADR-0033 takes the
worktrees that are behind and are not ready in this sense: those that
conflict, and those of a repository without the script. `gypaete ready` still
refuses a worktree that is behind: the agent that prepares its branch takes
main in first.

**Main that moves is a merge, whoever moved it.** The daemon notes where the
main working tree of each repository is, at each listing it makes, with the
number of that listing so that an older one tells nothing. When it is at
another commit of the same branch, the worktrees that it made late join the
line, as after a merge made by Gypaete. It lists a repository after each turn
of an agent there, which it only did while a line was there, and again when a
listing a client asked for shows the main working tree elsewhere. A main
working tree that goes to another branch did not move on.

## Consequences

- A commit of documentation on main no longer costs a turn to every agent
  that was ready. The test of the result is still paid, once for each merge.
- What is merged alone may no longer be what its agent tested: what is tested
  is the result, by the script. A worktree that is behind gets a merge commit,
  as those merged together have.
- `git merge-tree` runs once for each worktree that is ready and behind, and
  for each new commit of main: 17 ms each in the study of ADR-0044. A listing
  that knows the answer runs nothing more.
- Each turn of an agent in a repository has the daemon list it once more, as
  the clients already do on the same event.
- A commit made in a terminal where no agent runs, while no window lists, is
  seen at the next turn of an agent in that repository or the next listing.
  A main that moved while no daemon ran is not seen: a daemon that starts
  takes main as it finds it.
- Only Claude Code is asked, as before. Repairing a failed test is still the
  agent of ADR-0044, in the folder apart, asked for by the user: point 3 of
  the request, the agent of the branch that made the test fail, is in
  ADR-0056.

## Alternatives considered

- **A watch of the kernel on the log of `HEAD`**, with inotify. A commit made
  by hand would be seen at once. It is the first thing that would watch a
  repository, which ADR-0018 rules out, for a case the turns of agents
  already cover with eight of them at work. It can be added later, as one more
  event of the same kind.
- **Rebasing or merging main into the worktree from the daemon**, as ADR-0033
  rejected. It would write in a worktree under its agent. The result is tested
  apart instead, which touches no worktree.
- **Keeping the worktree ready without the script.** Main would move to a
  result nobody tested.
- **Still asking every agent, all at once.** Simple, and most of them would
  do it for nothing.

## References

- [`git merge-tree`](https://git-scm.com/docs/git-merge-tree)
- `crates/gypaete-daemon/src/repositories.rs` (`readiness`),
  `crates/gypaete-daemon/src/updates.rs` (`has_main_moved`).
