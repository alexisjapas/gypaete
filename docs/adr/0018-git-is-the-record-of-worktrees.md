# ADR-0018: Git is the record of worktrees, the daemon keeps a list of repositories

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0009](0009-git-and-github-through-clis-behind-traits.md),
  [ADR-0010](0010-worktree-model.md)

## Context

[ADR-0010](0010-worktree-model.md) decided the model: one task is one
worktree, one branch and one main agent; each repository declares a setup
script that runs after a worktree is created; worktrees go in a directory
Gypaete manages, outside the main checkout; a worktree with uncommitted
changes is not removed unless told to.
[ADR-0009](0009-git-and-github-through-clis-behind-traits.md) decided that
git is reached through the user's `git` program, behind a trait.

Neither says what the daemon stores, where that directory is, how a worktree
is named, where the setup script is and what runs it, or how a session and a
worktree are tied. Milestone 2 needs answers.

The architecture document planned SQLite for everything the daemon keeps
from one run to the next. Until now the daemon kept nothing: sessions live in
their hosts, and every file it writes is in the runtime directory, which
`$XDG_RUNTIME_DIR` places on a file system that is emptied when the user logs
out.

What was observed on 2026-12-23 with git 2.56.1:

- `git worktree list --porcelain -z` lists the main working tree first, from
  any directory of any worktree of the repository, with the branch of each
  and whether it is locked or can be pruned. The `-z` form came with git
  2.36 (its release notes: "introducing NUL terminated output format with
  `-z`").
- A worktree made or removed by hand, with `git worktree`, is listed or gone
  the next time, with nothing to tell Gypaete.
- `git worktree remove` refuses a worktree that holds modified or untracked
  files, and removes it with `--force`. A worktree that only holds ignored
  files is clean for git: it is removed without a question, the ignored files
  with it.
- `git check-ref-format --branch` expands shorthands such as `@{-1}` inside a
  repository, and accepts `@` as a name.

## Decision

**Git is the record of which worktrees exist.** The daemon stores no
worktree. It lists them by asking git, each time it is asked, so a worktree
made by hand is one like the others and one removed by hand is gone.

**The daemon keeps one list: the repositories it was told about**, each a
name and the path of its main working tree. A repository is added on request
and never found by scanning. Its name is made of letters, digits, `.`, `_`
and `-`, starts with a letter or a digit, and is unique. A name that is given
is taken as it is or refused. Without one, the repository is called after
its directory, as near as a name can be: what a name cannot start with is
left out, what it cannot hold becomes `-`, and a number is added when
another repository has that name (`.nixos-config` gives `nixos-config`, and
a second one `nixos-config-2`). A client that only lets a folder be chosen,
as the window does, can then add any repository. Forgetting a repository
deletes nothing.

**The list is one JSON file, `repositories.json`, in a data directory.** It
carries a version number. It is written beside itself and then renamed, under
a file lock, so that a reader never sees half of it and two daemons that share
the directory do not lose each other's change. A file of another version is
refused and left as it is. SQLite remains the plan for state that needs it
(history, the tracker of the backlog): a list of a few lines does not.

**The data directory is not the runtime directory.** It is
`$GYPAETE_DATA_DIR`, else `$XDG_DATA_HOME/gypaete`, else
`~/.local/share/gypaete`. It is never derived from `GYPAETE_RUNTIME_DIR`:
worktrees hold work that is not committed, and must not land on a file system
that is emptied at logout. It is an absolute path: a `GYPAETE_DATA_DIR` that
is not is read from the directory the daemon is started in, once, and an
`XDG_DATA_HOME` or a `HOME` that is not counts as not set. Git is given the
path of a worktree from the repository it belongs to, and a relative one
would name another place there.

**Worktrees are created in
`<data directory>/worktrees/<repository>/<directory>`.** The directory is
named after the branch, with every character other than a letter, a digit,
`.`, `_` and `-` replaced by `-` (`feat/scroll` gives `feat-scroll`). The name
of a worktree, in requests and in what clients show, is the name of its
directory wherever it is; the main working tree has the empty name. When two
branches lead to the same directory, the second is refused with the reason.

**A session is started in the worktree of a branch.** The request to create a
session can name a repository, a branch and a base. If the branch is checked
out in a worktree, wherever that is, the session joins it: this is how more
terminals are opened on a task. Otherwise the worktree is created, and the
branch with it if it does not exist, from the base or from what the main
working tree has checked out. A base given for a branch that exists is an
error. The repository is named, or is the one the request's directory is in.
There is no request that creates a worktree without a session.

**A session knows where it was started.** Its host keeps the names of the
repository and of the worktree, for the reason it keeps the status
([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)), and its
program gets `GYPAETE_REPOSITORY` (the main working tree) and
`GYPAETE_WORKTREE` (its own). A session that was only given a directory is
looked up with one `git worktree list`, when at least one repository is
known; that it cannot be told is not an error. These two variables are set
for each session or not at all: those of whoever asked for the session, which
may itself run in a session, are not passed on.

**The setup script is the executable file `.gypaete/setup` of the main
working tree.** It runs once, when a worktree is created, in the new worktree
and in the terminal of the session that asked for it, before the program of
that session. The daemon starts `gypaete after-setup <script> -- <program>`
in place of the program: that command runs the script, then replaces itself
with the program. When the script fails, the program is not started: the
session ends with the script's exit code and keeps its screen, and the
worktree stays as the script left it. A Ctrl+C typed meanwhile is for the
script: `gypaete after-setup` outlives it, and goes by what the script then
says, an end by the signal being a failure like another. The script of the
main working tree is used, not the copy of the new worktree: it works when it
is not committed, and checking out a branch does not run what that branch
brought.

**The teardown script is the executable file `.gypaete/teardown` of the main
working tree.** It runs once Gypaete removed a worktree, in the main working
tree, with the same two variables: `GYPAETE_WORKTREE` says where the worktree
was. It clears what the repository keeps for a worktree outside of it, which
git does not know of, as a directory of builds. The daemon starts it and
waits for nothing: it can have gigabytes to delete, and the worktree is gone
whatever it does. That it failed is in the log. The owner asked for it on
2026-12-23: 14 GB of builds were left by the first worktree they merged from
the window.

**A worktree is removed on request**, by `git worktree remove`, which decides
what uncommitted work is. The daemon refuses first, forced or not, for the
main working tree and for a worktree in which a session still runs: one that
was started there, or in a directory of it, and whose program has not ended.
It refuses as well while a session is being started for the branch of the
worktree or in a directory of it, and asks what runs only once no other
worktree can be created or removed, so that a worktree is not removed under a
session on its way to it. The branch stays, unless the request says that it
goes too: it is then deleted last, by `git branch --delete`, which refuses one
that is not merged.

A client can name the sessions of the worktree that are to be closed for it:
those its user was told of, and agreed to end. The daemon still refuses when
another is there. It looks for what git would refuse before it closes
anything, so that the sessions of a worktree that stays are left alone, and
asks git once they are gone.

Before it is agreed to, the user can be told whether the work is merged: how
many commits the worktree has that the main working tree does not
(`CompareWorktree`). It is asked of git each time and stored nowhere. It is
told, and refuses nothing, since the branch stays.

**A repository that was moved is told, not guessed.** Its path is the one
thing the daemon keeps that git does not. When it leads nowhere, the
repository is listed as missing, and `RelocateRepository` replaces the path:
the name, which is what everything else refers to, stays. `git worktree
repair` then ties the worktrees to it again, and the sessions kept as stopped
in the old directory are kept in the new one.

**Git is checked when it is first needed**, not when the daemon starts as
ADR-0009 said: a machine without git still gets sessions, and whoever asks
for a repository gets the message. The minimum is git 2.36. Everything that
runs git happens away from the thread that owns the daemon's state.

## Consequences

- Nothing can drift: there is no second list of worktrees to reconcile with
  git, and nothing to repair after the user ran git by hand.
- Each listing runs git once per repository, and each session started while a
  repository is known runs it once. Neither is on a path a keystroke takes.
  Nothing is cached. Clients that
  subscribed are told when the daemon makes or removes a worktree, and ask
  again. They are not told when git itself is used to: ADR-0009 wants that to
  come from file system notifications, which nothing does yet.
- Removal without `--force` deletes ignored files without asking, because
  that is what clean means to git. A `.env` that the setup script copied is
  lost with its worktree, as expected; so is anything else that was ignored
  and written there by hand.
- The setup runs where it can be seen, can ask a question and can be
  interrupted, with no new state and no log to find. Until it ends, the
  session shows the status of a plain program.
- A setup that failed is not run again: the next session for that branch
  joins the worktree as it is. Starting over means removing the worktree and
  asking again. There is no command to run the setup again.
- What a worktree that was removed with git kept elsewhere stays there: the
  teardown script only runs for what Gypaete removes.
- A script changed on a branch does not apply until it is in the main working
  tree.
- A session that could not be started after its worktree was created, for a
  program that does not exist for instance, leaves the worktree behind. With
  no setup script, nothing is missing from it.
- Where a session is said to be is where it was started. A shell that moves
  to another worktree is not followed.
- The path of a worktree holds the name of its repository. A repository that
  is forgotten and added again under another name keeps its worktrees where
  they are, and they stay usable: their name is the name of their directory.
- Worktrees are created and removed one at a time. A slow checkout delays the
  next worktree, not the sessions that ask for none.
- Whoever tries the daemon in a directory of their own must set
  `GYPAETE_DATA_DIR` too, or share the list and the worktrees of their real
  one.
- The protocol gains five requests, three replies and fields of two messages,
  all additions (ADR-0014).

## Alternatives considered

- **A table of worktrees in the daemon.** It could hold what git does not: the
  task, who created the worktree, whether its setup ran. It has to be
  reconciled with git every time the user runs git, and a wrong row hides or
  invents work. What git does not hold can be added later for the worktrees
  that need it, keyed by path.
- **SQLite now.** One store for everything to come. A dependency with C code
  and a schema to migrate, for a list that is read whole and changed by hand a
  few times a year. The file is read once when the move is made.
- **Worktrees inside the main checkout**, in an ignored directory. Easy to
  find. Everything that walks the tree sees them (search, file watchers, build
  tools), and ADR-0010 already said outside.
- **Worktrees next to the main checkout**, as `../<repository>-<branch>`, the
  usual way by hand. It fills the directory where the user keeps their code.
  It could become a setting.
- **Worktrees in the runtime or the cache directory.** Both can be emptied by
  the system, and worktrees hold work.
- **A configuration file that names the setup command.** Room for more
  settings, and no fixed file name. It needs a format and a parser for one
  value. Such a file can come later and default to this script.
- **The setup script of the new worktree**, as the branch has it. Versioned
  with the code it sets up. It does not work before it is committed, and it
  runs whatever a branch contains.
- **Running the setup in the daemon** and keeping its output. The session
  would start ready. It needs a place to show the output and the failure, a
  state for "being set up", and cannot ask anything.
- **A shell line, `<script> && exec <program>`.** No command of ours, but
  every argument has to be quoted for a shell that may not be there.
- **Deleting the builds of a worktree without a script.** Nothing to write in
  a repository. Gypaete would have to know where each tool keeps them, and to
  delete directories on a guess.
- **Running the teardown before the worktree is removed**, in a terminal, as
  the setup. It could read the worktree, and what it says would be seen. The
  removal would wait for it, and a script that fails would keep the worktree.
- **Checking git when the daemon starts**, as ADR-0009 put it. The message
  would go to a log, and a daemon that is only asked for terminals would run
  git for nothing.

## References

- [git-worktree documentation](https://git-scm.com/docs/git-worktree)
- [Git 2.36.0 release notes](https://github.com/git/git/blob/master/Documentation/RelNotes/2.36.0.adoc),
  read on 2026-12-23.
- `crates/gypaete-git/tests/git.rs` and `crates/gypaete-daemon/tests/daemon.rs`,
  whose tests hold what was observed of git.
