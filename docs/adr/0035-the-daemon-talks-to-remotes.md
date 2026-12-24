# ADR-0035: The daemon pushes, pulls and fetches, and fetches on a timer while a window is open

- Status: Proposed
- Date: 2026-12-24
- Refines: [ADR-0009](0009-git-and-github-through-clis-behind-traits.md) and
  [ADR-0018](0018-git-is-the-record-of-worktrees.md)

**In short.** The daemon tells how far each worktree is from the branch of the
same name on its remote, as git remembers it. On request it pushes that
branch, never by force, brings the worktree forward to it when that loses
nothing, and asks the remotes what they have. An open window asks for the
last one every five minutes, unless the user turns it off: it is the one
timer that looks for something new.

## Context

The owner asked on 2026-12-24 to see where a branch stands against its remote,
to push it, and to have the remotes fetched regularly. Gypaete merged on the
machine only, and said nothing of what was to be pushed.

The rule of the project is that nothing wakes up on a timer to see whether
something changed. A git remote tells nobody when it is pushed to: a webhook
needs a server that the forge can reach, and depends on the forge.

## Decision

**A branch goes to the one that has its name.** The remote is the one git is
told to push that branch to, or else the one it follows, or else the only one
there is, or else `origin`. Without any of these, nothing is compared and
nothing is offered. A branch that follows another name, as one made from
`origin/main` does, is still pushed under its own.

**What is told is what git remembers.** The listing of the worktrees has the
two counts, from the remote-tracking branch. No listing goes to the network.

**A push is a plain one.** It is never forced, and is not offered when the
remote has commits the branch does not. The first one has the branch follow
what it made, unless it follows something already.

**A pull only goes forward.** It takes what was fetched, with `--ff-only`. A
branch with commits on both sides is merged or rebased by the user or by an
agent.

**The window asks for a fetch every five minutes**, and as soon as it is
connected. The daemon leaves out a repository that was asked in that time, so
that several windows ask no more than one. Such a fetch cannot ask for a
password, and says nothing when it fails: the reason is kept, and shown next to
the counts. A fetch, a push or a pull the user asked for says what went
wrong. Each fetch is ended after two minutes. A setting turns the timer
off. Without a window, nothing is fetched.

## Consequences

- The remotes are contacted without the user asking each time, with their
  credentials, for every repository Gypaete knows. This is new: the setting is
  on by default, at the request of the owner.
- What others pushed is known five minutes late at worst, or at once with
  "Fetch".
- An SSH key that has to be touched, or an agent that asks for each use, can
  ask every five minutes. The setting is there for that.
- An idle window is woken up every five minutes. The rule against timers
  holds for all that can tell when it changes.
- A commit made outside of Gypaete is counted at the next listing, as nothing
  watches a repository.

## Alternatives considered

- **A timer in the daemon.** One place for it. It would run with nobody
  there to look at what it finds, for as long as the machine is on.
- **Fetching only when the user looks**, when the window becomes active or a
  repository is shown. No timer. The counts would be late exactly when they
  are read, and a window that stays open would never ask.
- **`git push` with the defaults of the user.** What it does depends on
  `push.default`, and can refuse or push elsewhere than what is shown.
- **`git pull`.** It merges or rebases by the settings of the user, and can
  leave a worktree in the middle of a conflict.
- **Leaving it to a terminal.** It works today, and shows nothing of where
  a branch stands.
