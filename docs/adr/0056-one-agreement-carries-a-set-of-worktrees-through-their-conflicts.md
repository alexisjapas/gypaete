# ADR-0056: One agreement carries a set of worktrees through their conflicts

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md) and
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md)

## Context

ADR-0044 merges at once the worktrees that go together. One that conflicts is
left out, joins the line of ADR-0033, and its agent takes main in once the
others are merged. It is then ready again, and the user comes back to merge
it. A set of five where two conflict costs the user two or three visits.

The owner asked on 2026-12-25 to agree once to a set: the first ones go, the
agents of those that conflicted adapt, and these go next without the user
coming back. ADR-0044 says that main never moves by itself with something the
user did not have in front of them, and refused a queue that merges by
itself. Resolving a conflict changes what was agreed to: the commit that goes
is no longer the one that was named.

What git can tell of a resolution, without reading it: whether the commits
that were agreed to are still in the branch (`git merge-base --is-ancestor`),
which commits came after and whether they are merges of main, and which files
the resolution changed beyond what git merges by itself (`git show
--remerge-diff`, since git 2.36). The owner does not read the code.

Three ways were compared.

| | What the user does | What it risks |
|---|---|---|
| 1. Everything stops, the user agrees again | One more agreement for each round of conflicts, usually one | Nothing new |
| 2. The user agrees again, shown only what the resolution changed | The same, and a diff to read | Nothing new; the diff tells little to someone who does not read code |
| 3. It goes if the check passes | Nothing more | A resolution that passes the check and is wrong reaches main unseen |

## Decision

**Way 3, within bounds that git checks, and only when the user said so.** The
question of a merge together has one more box, ticked: "Then merge those that
conflict, once their agents resolved it and the check passes". Unticked, it is
way 1, as today.

**After the first merge**, the agents of those that conflicted are asked at
once, all of them, rather than one at a time: no merge comes between, so none
of them works for nothing. Each takes main in, resolves, runs its tests and
says `gypaete ready`, as ADR-0033 asks.

**The next set goes by itself when every one of them answered**, each that is
ready again in it, and only if, for each:

- the commits that were agreed to are still in its branch: nothing was
  rewritten;
- what came after them is a merge of main and nothing else;
- that merge changes, beyond what git merges by itself, only the files that
  conflicted.

Then it is put together and checked as ADR-0044 says, and main moves if the
check passes. One that does not keep to these bounds stops there: its line
says what went beyond, and the user is asked, as in way 1. One whose agent
ended its turn without being ready stays out, and says so.

**When the check of such a set fails** and it holds one worktree, the agent
of that worktree is asked with what the check printed, once, and it goes
round as a conflict does. With several, nothing is guessed: main has not
moved, and the user chooses, as ADR-0044 says.

**It goes for two rounds at most.** After that, or when the user merges
something else meanwhile, the set is over and what is left is ready or late
as usual.

**What the user is told**, once it is merged: which worktrees went in which
round, and for each one that was resolved, the files of its resolution. Each
has a merge commit of its own (ADR-0044): `git revert -m 1` takes one back.

## Consequences

- A set of five where two conflict takes one agreement instead of two or
  three. The turns of agents and the runs of the check are the same as with
  way 1.
- ADR-0044 no longer holds as written: main can move by itself with a
  resolution that the user did not have in front of them, when they ticked the
  box. What they had in front of them is the set, the bounds and the check.
- A resolution that keeps to the files that conflicted, passes the check and
  drops what one side meant is merged without anyone looking, as a change
  that passes the tests and is wrong is today. The notice names the files.
- The set, its rounds and the commits agreed to are kept with the merge, in
  `together.json`, so that a daemon that starts goes on.
- Only Claude Code is asked, as for ADR-0033.

## Alternatives considered

- **Way 1 alone.** Nothing new to trust. One more visit for each round, for a
  user who would agree without reading.
- **Way 2.** The user sees exactly what is new. It costs as many visits as
  way 1, and shows code to someone who does not read it.
- **Way 3 without bounds.** Simpler. An agent that rewrote its branch, or did
  more than resolve, would reach main on the check alone.
- **Resolving in the folder apart**, which ADR-0044 left for later. One agent
  for all, and no worktree touched. It does not know what each change was for
  (ADR-0028); the agents of the branches do.
- **An agent that reviews each resolution before it goes.** A second opinion
  for the case the check misses. It costs a turn for every resolution, and is
  itself a word taken on trust. It can be added within these bounds.

## References

- [`git show --remerge-diff`](https://git-scm.com/docs/git-show)
- [`git merge-base --is-ancestor`](https://git-scm.com/docs/git-merge-base)
