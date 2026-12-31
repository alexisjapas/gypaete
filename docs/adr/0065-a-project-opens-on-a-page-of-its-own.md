# ADR-0065: A project opens on a page of its own

- Status: Proposed
- Date: 2026-12-31
- Refines: [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md)

## Context

The window shows places: a working tree, and the terminals in it. Nothing
shows a project as a whole. To know how one moves on, the owner goes through
its worktrees one by one, and what is in no worktree (the branches left aside,
when it was last worked on) is only in git.

The owner asked that a click on a project lead to a recap of all of it, not to
its first agent: how it moves on, who works on what, the branches, when it was
last worked on, some numbers, and the README.

Until now a click on the name of a repository folded or unfolded it in the
list. Of what the page needs, the window is told already of the working trees,
the sessions, what is ready and what waits, for every connected computer. It
is not told of the branches without a worktree, of the commits of the last
weeks, nor of the README.

The subjects of a project and the stage each is at are to be kept in files, by
a decision of their own. Nothing is known of them yet.

## Decision

**A click on the name of a repository opens the page of the project**, in the
place of the terminals. Folding moves to a sign of its own before the name. In
the folded list, a click on the upright name opens the page too. The page is
kept as the place shown, so the next window opens on it; Escape goes back to
where the user was.

**The page shows only what git and the daemon know.** Nothing is written in
the repository, and no progress is computed: a percentage would be invented.
From its top: the last commit, a bar for each day of twelve weeks and a few
numbers; what waits for the user, in gold, only if something does; the working
trees with their agents, a click going there; the other branches, the merged
ones by name only; the README. The order is one constant in the code, since
the owner is to choose it from drawings.

**One request, `ReadOverview`, brings what was missing**: the local branches
with their last commit and how far each is from the main working tree, how
many commits each day had, and the README. It does not repeat the worktrees and
the sessions, which clients follow already. The daemon keeps nothing: it asks
git each time. `gypaete project` prints the same in a terminal.

It is asked when the page opens, and again while it is open when the worktrees
changed, when an agent stops working and when the window is active again. There
is no timer.

**The overview is that of one computer**, this one when it has the repository.
The worktrees and the agents of the others are on the page, with the name of
their computer.

## Consequences

- Where a project is can be read after one click. One habit changes:
  the name no longer folds. The sign that folds is small, 15 pixels wide.
- Each reading runs git once for each branch that is told, 60 at most, and
  reads up to 256 KiB of README. The same git commands took 34 ms on this
  repository, with 5 branches and 405 commits; a large one was not measured.
- A commit made in another program is seen only at the next event, not at
  once.
- "Merged" means that the branch has no commit the main working tree lacks. A
  branch merged by squash is still said to be ahead, and when the main working
  tree has another branch checked out, all is told against that one.
- Branches that only another computer has are not shown, and its daemon is not
  asked: two histories would have to be brought together first.
- The README is shown as text: no pictures, no HTML, and links to files of the
  repository lead nowhere.
- An older daemon does not know the request. The page says so and shows the
  rest.

## Alternatives considered

- **Keep the click for folding, and open the page from a button or the menu.**
  No habit changes. What the owner asked for is that a project lead to its
  page, and one more button on each line is one more thing to read.
- **Show the page as a tab of the main working tree.** It would have the keys
  and the arrangement of tabs. But it is about all the working trees, and tabs
  are sessions: one that is not would need its own rules everywhere.
- **Have the window run git itself.** No request to add. It would not work for
  a repository of another computer, and the window is a client of the daemon
  only.
- **Several requests, one each for the branches, the days and the README.**
  Each could be asked again alone. They are read together and shown together;
  three answers would make the page move three times.
- **Send the worktrees and the sessions in the overview too.** One answer
  would hold the whole page, but the window would have two sources for the same
  thing, which could disagree.
- **Watch the repository** and refresh at each commit. More exact, but nothing
  watches a repository yet, and the page is looked at for a moment.

## References

- [ADR-0009](0009-git-and-github-through-clis-behind-traits.md), git through
  its command line.
- [ADR-0052](0052-what-a-client-keeps-of-a-daemon-is-named-by-its-computer.md),
  a repository that two computers have.
- `crates/gypaete-desktop/src/workspace/project.rs`,
  `crates/gypaete-daemon/src/overview.rs`,
  `crates/gypaete-git/src/history.rs`,
  `crates/gypaete-cli/src/project.rs`.
