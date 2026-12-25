# ADR-0060: What is not committed is committed from the changes, all at once, by the user

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0009](0009-git-and-github-through-clis-behind-traits.md),
  [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md) and
  [ADR-0036](0036-the-changes-are-beside-the-terminal.md)

**In short.** Under "Not committed", in the changes of any working tree, the
main one included, the user writes a message and clicks "Commit". The daemon
commits the files that were listed there, all of them, as they are on the
disk at that moment, with the git of the user. It refuses while an agent of
that working tree works or waits for an answer, and when the commit that is
checked out is no longer the one of the list. Nothing is pushed.

## Context

Milestone 3 has "Commit from the tool". The agents commit their own work:
[ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md) tells
them to, and a worktree that holds something not committed cannot be said to
be ready. What is left is what nobody committed:

- a file the user changed in an editor or a terminal, in the main working
  tree or in a worktree;
- the last changes of an agent that ended its turn on a question, or whose
  session was closed;
- what a merge of worktrees, or an agent in the main working tree, left
  behind.

The user can commit it in a terminal today, or ask an agent to. The changes
([ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md)) already
show it, under its own heading, beside the terminal
([ADR-0036](0036-the-changes-are-beside-the-terminal.md)). The daemon already
writes to git for the user: it merges, pushes and pulls
([ADR-0035](0035-the-daemon-talks-to-remotes.md)), with the program of the
user ([ADR-0009](0009-git-and-github-through-clis-behind-traits.md)).

An agent that works changes files and runs git itself: a commit made at the
same time takes half of what it does, or finds the index locked.

## Decision

**All of what is listed, in one commit.** The heading "Not committed" has a
box for the message and a button, "Commit". What is committed is every file
of that part of the list, untracked ones included, deleted ones as deleted,
and a renamed one under both of its names: the request carries the paths. A
file that appeared since the list is left out, and one that changed since is
committed as it is now. What the user had put in the index of git by other
means and is not in the list stays there, out of the commit.

**The user writes the message.** It can have several lines; it is given to
git as it is, which tidies it as `commit.cleanup` says: by default it only
takes out blanks at the ends of lines and empty lines around it, and a line
that starts with `#` stays. An
empty one is not sent. No editor is opened, and nothing proposes words.

**From any working tree.** The main working tree has only this part, a
worktree has it after its commits. It is the same request for both.

**Not while an agent is at work there.** The daemon refuses when a session of
that working tree has an agent that is not at rest, as it refuses to hand it
a message (ADR-0032): one that works, waits for an answer, or of which
nothing is known. A session without an agent, such as a shell, is not in the
way. The window says why before it is clicked, and the daemon checks again
when it is asked.

**Of the commit that was listed.** The request names the commit the list was
made from (`head` of `WorktreeChanges`). When another one is checked out, the
daemon refuses: the list is to be made again.

**With the git of the user.** It runs `git add` and then `git commit` on the
listed paths, from a list it writes to git, with the message on the input.
Hooks, signing and the identity are those of the configuration. Nothing
prompts on a terminal, as the daemon has none: a hook or a signature that
asks there fails, and git's words are shown. It runs on a thread of its own,
with the daemon's other changes to repositories, for as long as the hooks
take.

**Nothing follows on its own.** Nothing is pushed: "Push" is next to it
already. The daemon says that worktrees changed, so that the changes and the
lines of worktrees are asked again.

## Consequences

- The commit takes in what was listed, not each line as it was read: an edit
  made in an editor between the list and the click goes in with the rest.
  "Refresh" shows it first.
- One file cannot be left out. Whoever wants part of it uses a terminal, or
  asks the agent.
- A commit in a worktree that an agent declared ready makes it no longer
  ready, as any commit does (ADR-0028). A ready worktree has nothing that is
  not committed, so it is not offered there anyway.
- A commit during a merge that is not finished is refused by git, which says
  why: git does not commit part of a merge.
- A pre-commit hook that runs the tests holds the daemon's other changes to
  repositories until it ends.
- The protocol gets a request, `CommitChanges`, and `gypaete-git` a way to
  commit, behind its trait.

## Alternatives considered

- **By file, with a box for each.** The user chooses what goes in. It needs
  a selection that follows the list as it changes, for what is mostly a few
  files left over; it can be added to this request later, as it already
  carries the paths.
- **By line, as `git add --patch`.** The finest choice. A view of the index
  to keep, beside that of the working tree, for a case a terminal does well.
- **Everything that is not committed at the moment of the commit**
  (`git add --all`, without paths). A shorter request. It would take in files
  the user never saw listed.
- **The agent writes the message**, asked through its terminal. Better words
  for what it did. It is often not there for what is left, and the user then
  waits for a turn to commit two files.
- **Committing while an agent works**, the user's choice. The commit could
  take half of an edit, and the agent would find a commit it did not make.
- **Pushing after the commit.** One click less. A push goes to others, and
  stays a choice of its own.
- **A command of the client, `gypaete commit`.** The agents have git, and the
  user a terminal: the window is where it was missing.

## References

- [`git commit`, on `--pathspec-from-file` and `--file`](https://git-scm.com/docs/git-commit)
- [`git add`](https://git-scm.com/docs/git-add)
