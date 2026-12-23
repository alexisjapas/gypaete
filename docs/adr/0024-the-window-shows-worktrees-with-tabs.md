# ADR-0024: The window shows working trees, each with tabs, and what is new is a worktree

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0010](0010-worktree-model.md),
  [ADR-0018](0018-git-is-the-record-of-worktrees.md)

## Context

The window listed sessions: one line for each, under the heading of the
working tree it runs in
([ADR-0018](0018-git-is-the-record-of-worktrees.md)). An agent was started
by typing its name in a terminal, or through the prompt for a task, which
asks for a branch and a command.

On 2026-12-23 the owner asked for the window to be arranged as Orca is:

- the repositories, and above them what is in no repository;
- in a repository, one main place, which is the repository itself, and a
  worktree for anything else that is started;
- in each place, as many agents and terminals as wanted: a place is not one
  terminal;
- the worktrees drawn under the main one as `tree` draws a directory, so
  that being in a worktree is seen at a glance;
- a name given to a new worktree without a question, which the user can
  change, and which is kept once changed;
- tabs first, then several of them side by side.

The owner used it the same day, and changed two of these: a new worktree is
to ask for its name, with one proposed, so that worktrees are not made one
after the other without a thought; and tabs are to be dragged where they are
wanted, beside or above one another, with no button for it.

[ADR-0010](0010-worktree-model.md) says: one task, one worktree, one branch,
one main agent, with additional terminals.

The owner also asked what such a place should be called. The documentation
of twelve tools that run coding agents in parallel was read on 2026-12-23:

| The place an agent works in is called | By |
|---|---|
| workspace | [Conductor](https://www.conductor.build/docs/concepts/workspaces-and-branches), [Vibe Kanban](https://vibekanban.com/docs/workspaces/index.md), [Paradev](https://docs.paradev.com/llms-full.txt), [Sculptor](https://github.com/imbue-ai/sculptor/blob/main/docs/help/workspaces.md), [cmux](https://cmux.com/docs/concepts) |
| worktree | [Orca](https://orca.dev/docs/model/worktrees), [Zed](https://zed.dev/docs/ai/parallel-agents), [Nimbalyst](https://nimbalyst.com/docs/developer-features/worktrees.md) |
| session | [Claude Squad](https://github.com/smtg-ai/claude-squad), [Claude Code](https://code.claude.com/docs/en/desktop) |
| task | [Emdash](https://emdash.com/docs/tasks) |
| nothing: a tab or a pane | [Warp](https://docs.warp.dev/code/git-worktrees/) |

- Orca says both. Its page on worktrees reads "top-level rows are projects
  (one project = one git repo or a related cluster)" and "Each worktree has
  its own branch, its own files on disk, and its own agent terminals", and
  uses "workspace" for the same thing. Its page on
  [tabs](https://orca.dev/docs/model/tabs-panes-splits) reads "Each tab
  holds one thing: a terminal, an editor buffer, a browser, a diff, a PR."
- The directory the repository was cloned into is "the main checkout" for
  Conductor, Nimbalyst, Paradev, Claude Code and Orca. Git says "main
  worktree" and, for the others, "linked worktree"
  ([git-worktree](https://git-scm.com/docs/git-worktree)).
- Outside of these tools, "workspace" already means other things to a
  developer: the packages of one repository
  ([Cargo](https://doc.rust-lang.org/cargo/reference/workspaces.html), npm,
  pnpm, Yarn), the folders open in a window of an editor
  ([VS Code](https://code.visualstudio.com/docs/editing/workspaces/workspaces)),
  a development environment on another machine
  ([Coder](https://coder.com/docs/user-guides/workspace-management), DevPod),
  an organisation (Slack, Notion, Linear). "Session" is one terminal in
  iTerm2, what holds windows in [tmux](https://man.openbsd.org/tmux), and one
  piece of work of an agent for GitHub Copilot and Devin. "Worktree" and
  "branch" were found with the meaning git gives them, and for "worktree" one
  more: any folder that Zed has open.

## Decision

**The window shows places, and a place holds tabs.** A place is a working
tree: the main working tree of a repository, one of its worktrees, or
"Terminals" for what is in no repository. A tab is one session of the
daemon: one program in one terminal, an agent or a shell. A place holds as
many of either as are opened in it. This
replaces the "one main agent" of [ADR-0010](0010-worktree-model.md): how many
agents work in one working tree is for the user to decide.

**The words are those of git.** The window says "worktree" for what holds
tabs, and shows each working tree by the branch it has checked out. It says
"tab" for what a place holds. It has no word of its own for a place. The
daemon, the protocol and the command line keep "session" for one program in
one terminal.

**The list is a tree.** A repository has a line with its name. Under it
come its main working tree, then its worktrees, each tied to what is above
by a line as `tree` draws one, in a colour that the heading above the tabs
of a worktree has too, with the word "worktree". The line of a place says
what its tabs say together: the most pressing state among them, an agent
that waits before one that is done before one at work, and how many tabs
there are when there are several.

**What is new is a worktree.** The `+` of a repository makes a worktree, on
a new branch that starts from what the main working tree has checked out,
and opens a tab in it once its name is agreed to: the agent that is preferred
([ADR-0025](0025-the-daemon-knows-which-agents-are-offered.md)), or a
terminal when none is. The main working tree is the one place of a
repository that is not made: tabs are opened in it as in the others.

**A name is proposed, and agreed to.** Before a worktree is made its name is
asked, in a line that holds one already. Enter agrees to it, and what is
typed takes its place. The daemon proposes it (`ProposeWorktree`), since it
is the one that knows the branches. The name is that of the branch and of the
directory.

**The daemon names what nobody named.** A session asked for in a worktree
with an empty branch gets a new branch and a new worktree, both called by a
word from a list in the daemon: the first one, from a place in the list
that the clock chooses, that is neither a branch of the repository, nor one
of its worktrees, nor a directory where its worktrees are made. When every
word is taken, the words are tried again with a number.

**Giving another name is renaming the branch.** `RenameBranch` runs
`git branch --move` in the worktree. The directory keeps the name it was
made with, and so does the name the daemon and the command line call the
worktree by. Nothing renames a branch afterwards. The branch of a main
working tree is not renamed from the window.

**Several tabs of a place share the screen**, in rows and columns that hold
one another. A tab is dragged onto a terminal to be put at its left, at its
right, above it, below it, or in its place, and what is between two
terminals is dragged to share the room otherwise. One of them has the keys,
and is marked. A tab that is selected while it is not on the screen takes
the place of the one that had the keys. A tab dropped on a side of its own
terminal leaves the rest to the tab that was looked at before it. All of it is
view state, which the next window takes up: the window keeps it, and no other
client hears of it.

**What ends or removes something is in a menu only**, that of a right click,
and asks first when something would be lost: a button is one stray click away.

## Consequences

- An agent in a worktree of its own is a click and Enter away.
- A worktree whose name was only agreed to says nothing by it until its
  branch is given another. Its directory never says more: `gypaete worktree
  list` shows the word beside the branch.
- Making a worktree is quick, for what one costs: its files on disk, a cold
  build, and the setup script of the repository
  ([ADR-0010](0010-worktree-model.md)). Removing one is still asked for, and
  asked about.
- A session no longer has a line of its own. What a tab says is seen on the
  line of its place only as the most pressing state of the place, and in the
  notifications, until that place is shown.
- Several agents can now be started in one working tree from the window, as
  easily as one. Nothing keeps them from changing the same files.
- A terminal that shares the screen is smaller than the window: its program
  is told of its new size each time that changes, and all along while what
  is between two terminals is dragged, as when the window is resized.
- A daemon from before this decision refuses an empty branch and does not
  know the new requests. The window says that the daemon is another build
  and offers to restart it
  ([ADR-0019](0019-the-daemon-is-replaced-on-request.md)).
- The list of words is ours to keep: seventy-three of them today.

## Alternatives considered

- **Call a place a "workspace".** It is the word of five of the twelve
  tools, and Orca uses it too. It hides that the place is a git worktree,
  which is what a developer has to know to understand what is shared and
  what is not, and it already names other things in Cargo, in npm and in
  the editors. Not chosen.
- **Call it a "session" or a "task".** "Session" is what the daemon and the
  command line call one program in one terminal, and what Claude Code calls
  a conversation. "Task" promises that the window knows when the work is
  done.
- **Keep one line for each session.** Everything is seen without a click.
  The list grows with every terminal, and the owner asked for tabs.
- **Open what is new in the main working tree, and make a worktree on
  request.** Fewer worktrees to pay for. Two agents in one directory is what
  [ADR-0010](0010-worktree-model.md) is there to avoid, and the owner chose
  a worktree for anything new.
- **Make the worktree at once, and name it afterwards.** It is what was
  first built: nothing was asked, and the branch was renamed later. The
  owner found that worktrees were made too easily, one after the other.
- **A name of the window's own, kept beside the branch.** Renaming would
  touch nothing in git. There would be two names for one thing and a file
  to keep one of them, and the branch is what is pushed and reviewed: it is
  the name that has to say what the work is.
- **Move the directory when the branch is renamed** (`git worktree move`).
  The two names would agree. The programs that run there were started in
  that directory, and would find it gone.
- **Name the branch after what the agent is asked to do.** It needs a model,
  or reading the conversation, and Gypaete does neither
  ([ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md)).
- **Columns only, in the order of the tabs**, all shown by one button. It is
  what was first built, and it has less state. The owner asked for the rest
  as soon as it was used: a terminal under another, and room given to one.

## References

- [ADR-0010](0010-worktree-model.md), the worktree model.
- [ADR-0018](0018-git-is-the-record-of-worktrees.md), git as the record of
  worktrees.
- [ADR-0025](0025-the-daemon-knows-which-agents-are-offered.md), the agents
  that a tab can start.
