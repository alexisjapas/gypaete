# User guide

How to use Gypaete as it is today. How far each part was tried is in
[status.md](status.md), what comes next in [roadmap.md](roadmap.md), and how
it works inside in [architecture.md](architecture.md).

- [Install and run](#install-and-run)
- [The window](#the-window)
- [Worktrees](#worktrees)
- [Agents](#agents)
- [Review and merge](#review-and-merge)
- [What agents ask you](#what-agents-ask-you)
- [What agents explain to you](#what-agents-explain-to-you)
- [Requests that are about something else](#requests-that-are-about-something-else)
- [Sessions that outlive the window](#sessions-that-outlive-the-window)
- [The icon of the notification area](#the-icon-of-the-notification-area)
- [The terminal](#the-terminal)
- [The command line](#the-command-line)
- [Settings and environment](#settings-and-environment)
- [What is not there yet](#what-is-not-there-yet)

## Install and run

Gypaete runs on Linux and is built by a Nix flake. A setup without Nix is not
documented yet. Git 2.38 or later is needed.

Without cloning the repository:

```sh
nix run "https://github.com/alexisjapas/gypaete/archive/refs/heads/main.tar.gz"
```

The first run compiles everything. If Nix answers that `nix-command` is
disabled, flakes are not enabled in its configuration: add
`--extra-experimental-features 'nix-command flakes'` after `nix`.

From a clone:

```sh
nix run path:.                     # the window
nix run path:.#gypaete -- list     # the command-line client
```

The `path:.` and the long URL are not optional for now: this repository uses
git's SHA-256 object format, which released versions of Nix cannot read. The
usual `nix run github:alexisjapas/gypaete` only works with Nix 2.37, which is
not released yet. [CONTRIBUTING.md](../CONTRIBUTING.md#why-path) explains what
that changes, and how to work on the code.

## The window

The window lists working trees: "Terminals" for what is in no repository, then
each repository with its main working tree and, drawn under it as a tree, its
worktrees. "Add a repository" is under the list. The sessions of the working
tree that is chosen are tabs above the terminal, as many agents and shells as
you open there. Each tab is a page, which holds one terminal or several side
by side.

| Keys | What they do |
|---|---|
| Ctrl+Shift+T | Opens a terminal on a page of its own |
| Ctrl+Shift+O, Ctrl+Shift+E | Opens a terminal at the right of the one that has the keys, or under it, on its page |
| Ctrl+Shift+arrows | The terminal on that side, on the page |
| Ctrl+Shift+W | Closes the terminal that has the keys |
| Ctrl+Tab, Ctrl+Shift+Tab | The next page, the one before |
| Ctrl+Shift+PageDown, Ctrl+Shift+PageUp | The next working tree, the one before |
| Ctrl+Shift+N | Asks for a branch and a command, and starts them as a task |
| Ctrl+Shift+H | Shows all projects, or goes back to what was there |
| Ctrl+Shift+D | Shows the changes of the working tree |
| Ctrl+Shift+Q | Shows or hides the question of the agent on the screen; else all that waits for you |
| Ctrl+Shift+C, Ctrl+Shift+V | Copy, paste |
| Ctrl+Shift+Space | [Dictates](#your-voice) where you write |
| Ctrl+plus, Ctrl+minus, Ctrl+0 | Larger, smaller, back to the size of before: the whole window |

- **The zoom** makes the whole window larger or smaller: the terminals, the
  list, the tabs, the buttons, the menus and what is read beside the terminals.
  When the zoom leaves too little room for the words of the list, it is folded
  until there is room again.
  It goes from 50% to 300%, by the steps of a browser, and is one for every
  window. The next window opens with it. Ctrl+= and Ctrl+Shift+= are Ctrl+plus
  too, for the layouts that have plus under Shift, and so are the plus and the
  minus of the numeric pad. The wheel with Ctrl held zooms too, wherever the
  pointer is. Ctrl+Shift+minus, which is Ctrl+_, is left to the program in the
  terminal.

- `exit` in a terminal closes its tab. Any other session whose program ended
  stays, with its last screen, until it is closed. Closing one whose program
  still runs is asked first.
- **A new tab is a page of its own**, at the end of the tabs, whatever is
  arranged on the others: they stay as they were. Going back to a page finds
  its terminals where you left them, and the keys with the one that had them.
  A notification, or the list of what waits, shows the page of its agent as it
  is.
- **Terminals share a page.** Drag a tab onto a terminal: it goes on the side
  of the edge you are nearest to, with all the terminals of its page. To bring
  it to a page that is not shown, hold it still over the tab of that page: the
  page opens after a moment, and you drop it on a terminal there. Let go on a
  tab at once, it goes beside the terminal that has the keys there. The tab
  that is shown, alone on its page, can be dragged to a side of its own
  terminal: the page you looked at before it takes the rest.
- **The tab of a page of several** shows the mark of each of its terminals,
  and the name of the one that has the keys. It is drawn as waiting when one
  of them waits.
- **Each terminal of such a page has a bar** above it, with its mark and its
  name, to hold it by. Dragged onto another terminal, it moves there; dragged
  between two tabs, or after the last one, it is a page of its own there, and
  so it is on the tab of its own page or anywhere else in that bar; held over
  another tab, it goes to that page. "Move to a page of its own" in the menu of
  the bar does the same, and the others take its room. "Close page" in the
  menu of the tab closes all of it, after a question when something still
  runs.
- **Tabs are put in another order** by dragging them between two others.
- Drag what is between two terminals to give one more room, down to some
  twenty columns, and double-click it to make them even again. Where the
  window is so small that a terminal of a page would have fewer than twenty
  columns or five rows, the page shows the one that has the keys alone, under
  the bars of all of them: a click on a bar shows that one. They are side by
  side again as soon as there is room.
- **The list.** Drag its edge to give it another width, and double-click the
  edge to fit the list to its words, or to give it back its standard width. A
  click on the eye folds the list to the names of the repositories, written
  upwards, and unfolds it.
- **The line of a place.** After the name of a branch is how far it is from
  its remote: "main ↑3" has three commits to push, "↓2" two to pull. A place
  with several tabs has their number at the end of its line, in a small
  square: the tabs above its terminal, a page of several terminals being one,
  and those that are stopped too. Their tips say both in words.
- **All projects.** A click on "All projects", above the repositories in the
  list, or Ctrl+Shift+H opens a page with a line for each of them. In gold at
  its top is [what you have to decide](#what-you-have-to-decide) in any of
  them, and beside it, quieter, the worktrees that are ready to be merged and
  the agents that cannot go on. A click on one goes where it is answered. The
  line of a project has its name and the first
  sentence of its README; the agents at work and what they are on, or since
  when nothing was committed and the topic that can go on or start next; a
  square with a sign for each topic, whose name is under the pointer; and a
  bar for each of the last 16 days, all projects on the same scale. A click on
  an agent goes to its terminal, and one anywhere else on the line opens the
  page of the project. The arrows go through all of this, Enter opens, and
  Escape goes back to where you were. The next window opens on this page when
  the last one was left on it.
- **The page of a project.** A click on the name of a repository opens it:
  when it was last worked on, a bar for each day of the last twelve weeks, a
  few numbers, what you have to decide there and what else waits for you, who works in which working tree and
  how far each is, the other branches, and the README. A click on a working
  tree, an agent or a question goes to it; "Merge" is there for a worktree
  that is ready. Escape or Ctrl+Shift+W goes back to where you were. "Ahead"
  and "behind" are said against the branch of the main working tree, and a
  branch that is not ahead of it is merged. Pictures and HTML of the README
  are left out. When the repository is on two computers, the worktrees and
  the agents are those of both, and the rest is what this computer has.
- **The topics of a project.** When the repository has
  [topics](#worktrees), its page begins with them, as a graph or as a board:
  the switch is at the top right, and the next window opens as you left it.
  In the graph each theme has a lane, and each card its title, where it stands
  and a bar for its steps. A solid link comes from something that is there, a
  dotted one from something that is missing. A board has a column for each
  stage. A click on a card, or the arrows, choose it: under the graph is what
  to finish first, in order, what it opens the way to, its steps and its text.
  "Start an agent" is there for a topic that lacks nothing: it proposes a
  worktree of the same name and shows you what the agent is asked first.
  "Start several", at the top, lists all the topics that lack nothing and have no
  agent. What is still an idea is not ticked: you choose. You tick up to nine, say
  which model and which effort they all run with, and each gets an agent in a
  worktree of its own, while you stay on the page. On an idea, the agent is asked
  to put to you what there is to decide before it builds anything.
  Meanwhile an agent that can write nothing looks at which files each topic would
  change, in a tab "Foresees" of the main working tree. Once it has said so, those
  that should merge without a conflict are ticked, unless you ticked something
  yourself: a button then ticks them. Under each topic is what it shares files
  with, among those that are ticked or at work. You do not have to wait for it, and
  it is asked again only once the main branch moved or a topic is new. It needs
  Claude Code, and uses your subscription.
  With [another computer](#two-computers) paired, "Start an agent" and
  "Start several" say on which one the agents start: this one, unless you choose
  another.
- **Auto-mode**, beside it, goes through topics without you. You tick them,
  those that need another one included, choose one batch or to keep going, and
  how many topics a batch has at most, from one to nine: that number is kept for
  the project. An agent that can write nothing first says which files each topic
  would change, and those that share none start together. Once each is
  reviewed, and the tests pass on all of them together, they are merged into the
  main branch of that computer and their worktrees are removed. Nothing is
  pushed. An agent repairs once what makes the tests fail. A topic whose file
  was not brought up to date goes back to its agent.
  What is left to you: a question of an agent, something to decide, a decision
  record that is still proposed, a review that leaves a point open, what should
  perhaps not leave the computer, and any change to `AGENTS.md`, `CLAUDE.md`,
  `.claude` or `.gypaete` besides its topics. Such a topic holds no other back.
  The page says where each topic is, and a click goes to its worktree. "Stop
  after this batch" and "Stop now" end it; the agents at work finish what they
  are on. It ends by itself when nothing can start or when a batch merged
  nothing, or when the tests still fail after a repair, and a notification says
  what is left. A program you left running in a worktree keeps it from being
  merged until you end it. Close to a limit of your
  subscription, the next batch waits until that limit starts again.
  It needs `.gypaete/check` and the review of the work, and is not for a
  project that merges by pull request.
- **Leading a project from its page.** To the right of the page is the
  conversation with the agent of the main working tree, on trial and for Claude
  Code only as [any conversation](#an-agent-without-its-terminal). Say there what
  you want: it writes a topic or changes one, which the page shows at once, and
  proposes agents for them, in cards above the box, which you start with a
  click. It is the conversation of its tab, so what you began to write, what you
  unfolded and how far you scrolled are the same in both.
  Without an agent there, what you write or dictate starts one. One that runs in
  its terminal is brought to the page with "Talk to it here".
  Drag its edge to make it wider, double-click the edge for the standard width,
  and the cross puts it away: "Conversation", at the end of the tabs, brings it
  back. In a narrow window it is a line under the page, with the last thing the
  agent said and a box; a click on it opens the conversation in the place of the
  page. The arrows are for the topics until you click in the box, and Escape
  gives them back. It stops nothing here, as it does in the tab: to stop what
  the agent does, click "Stop".
  Only in a project that has topics is this agent told to write them: "Setup" has
  an agent write the first ones. It is told to commit the files of
  `.gypaete/topics` it changed, those alone, and to push nothing. Gypaete does
  not enforce that: the agent commits as you let it run commands.
- **The agent of a topic.** "Go to its agent", or Enter, goes to the one that
  is on it. A topic belongs to an agent when the branch it is on has the name of
  the topic, or when the file of the topic names that branch. What is finished is folded, unless
  something that is not needs it; the board folds what was put aside too.
  A topic with something to decide is gold, and its card says what.
  While an agent is at work on a topic, a light goes slowly round the border of its
  card, on the graph and on the board. It stops when the agent waits for you or is
  done. With the animations off in the settings, the border is a stronger blue
  instead, and still.
- **What you have to try.** A topic that is in trial begins with what there is to
  try: what to open, what to do and what should happen. Its card says how many
  of them you tried. Under each, "It works", or "Something is wrong" with your
  words; "Undo" takes it back. What you found is kept by this window, also when
  you close it, and nobody is told until you choose "Give this to an agent": all
  of that topic then goes to the agent that is on it, once it is at rest, or to
  one you agree to start, after reading what it is asked. It takes out what
  works, corrects the rest and has you try that again. When what there is to try
  is written again before you gave your answers, it is to be tried again, and what
  you wrote is wrong stays under it, to be given with the rest. The steps and the rest of
  the text are folded under it. A topic that does not say what to try is shown
  as any other.
- **What is set up in a project.** "Setup", at the top right of its page, has a
  line for each thing a project can have to be worked on with agents: a copy
  online, instructions for the agents, a check before a merge, versions. None
  of it has to be there, and nothing else in the window speaks of it. A line
  says whether it is in place, missing, to be corrected, or not known, with
  what was found: Gypaete looks at files and asks git, without the network, when
  the page is shown. A click opens the line, on what it brings, what it implies
  and what can be done:
  - an agent, in a worktree of its own. You read what it is asked, and can
    change it;
  - Gypaete itself, for what needs no thinking: leaving out what is generated,
    giving all agents the same instructions, letting a script run. What is
    written is shown first, and it is done in a worktree that you merge;
  - a private repository at GitHub, with `gh` when it is installed and logged
    in, and a look for known faults in what the project uses, with `cargo
    audit`, `cargo deny`, `npm` or `pnpm` when they are there. What leaves the
    computer is said over the button;
  - a look at the whole history for passwords and keys, on this computer, for
    five minutes at most. The line then says where each is, never what it is,
    and an agent can be asked to deal with them;
  - "Not for this project", which is kept on this computer and can be taken
    back. What you kept on this computer only for that line is still used until
    you stop it, on the same line.

  When a project is on two computers, the page says which copy was looked at.
- **A new version.** "New version", in the menu of a repository and on the line
  of its versions, proposes the next number in the form of the last tag, or
  the one a file of the project already says, with what came since. It says
  when the folder is not on the main branch and when a file says another
  number, which an agent can be asked to correct. Nothing is marked before you
  click. "Put it online too" is a box that is not ticked: under it are what
  goes there, each place it goes to, the `pre-push` hook if one runs before,
  and the workflows of GitHub that start for that name, or that may when
  Gypaete cannot tell. A service that is told what to do elsewhere than in the
  files of the project is not known. Only that version is sent, with the
  commits it needs.
- **Agents at work, as it happens.** On that page the card of a topic says what
  its agent is doing now, such as "Edits view.rs" or "Runs cargo test", and "At
  work now" has every agent of the project, on every computer. Only the name of
  a file, or a common program and task from a list of Gypaete, is shown there:
  any other command is "Runs a command". What an agent waits for can be a command:
  it is in the panel of what waits for you and in the list, where you have to read
  it to answer, and elsewhere on the page it is "Waits for you".
  It is told by Claude Code only: another agent is shown as at work.
- **Folded repositories.** A repository where nothing is active is folded to
  its name: no session runs there, no question waits, no worktree is ready to
  be merged. One that two computers have is active when it is on either, and
  folds whole. Beside its name are how many working trees it hides and, if you
  folded it while an agent works or waits there, that agent's mark. Its `+`
  stays. A click on the small arrow before its name folds or unfolds it. What
  you choose lasts until
  something starts or stops being active there. Then the repository unfolds
  if it became active, and folds if it did not. Anything that takes you to one
  of its places unfolds it, a key or a notification for example. The
  repository you are in does not fold by itself. One you leave folds only once
  the pointer is off the list, so that no line moves from under it. Nothing is ended or forgotten, and the
  next window starts again from what is active.
- A right click on a line or a tab opens a menu. What closes, removes or
  forgets something is there.
- The window has a light theme and a dark one: the sun or the moon under the
  list changes it, for the terminals too.
- The next window opens as the last one was left: its size, its theme, the tab
  it showed, its pages and their order.

## Worktrees

A task can have a worktree of its own, so that two agents never edit the same
files.

- **From the window.** The `+` of a repository makes a worktree on a new branch
  and starts your preferred agent in it. It asks for a name, and proposes one,
  such as `tarn`: Enter takes it, and typing replaces it. "Rename branch" in
  the menu of its line gives it another one later.
- **With a command.** Ctrl+Shift+N asks for a branch and a command and starts
  that task. Quotes keep an argument with blanks together, as in
  `fix/wheel claude "the wheel scrolls the wrong way"`.
- **From a terminal.** `gypaete repo add`, typed in a repository, makes it
  known. `gypaete new --worktree fix/scroll -- claude` then starts the program
  in the worktree of that branch: both are created if need be, under
  `~/.local/share/gypaete/worktrees`, and the same command typed again opens
  another terminal in the same worktree. `gypaete worktree list` shows the
  worktrees with their sessions, and `gypaete worktree remove` deletes one,
  unless a session still runs in it or, without `--force`, it holds work that
  is not committed.

A repository can have executable scripts:

- `.gypaete/setup` runs in each new worktree, in the terminal of the session
  and before its program, to copy a `.env` or install dependencies.
- `.gypaete/teardown` runs once a worktree was removed, to clear what is kept
  for it elsewhere, as a directory of builds.
- `.gypaete/check` runs the tests before several worktrees are
  [merged at once](#review-and-merge).
- `.gypaete/scan` looks for [what should not leave your
  computer](#what-should-not-leave-your-computer), in the place of Betterleaks.

These scripts, with `.gypaete/review` and `.gypaete/areas`, can also be kept on
this computer only, for a project that is not to have them: on
[its page](#the-window), the line of each, once an agent wrote it in its
worktree, shows all of it and keeps it out of the project. What the project has
itself is always used first, and the scripts for the setup and the teardown go
together: with one of them in the project, neither of yours is used. They are
for the project they were written for, known by its first commits: when its
history was written again, or for another project, they are not used, and the
line says so. Another project made from the same template, put in the place of
the first without forgetting it in Gypaete, begins with the same commit when it
kept the history, and uses the same files.

The folder `.gypaete/topics` of a repository can say what the project works on,
one small text file for each topic: what it is for, its stage, its steps.
`gypaete topic list`, typed in the repository, lists them, and `gypaete topic
--help` says how they are written and changed, by hand or by an agent. They are
as public as the repository. A topic can have a theme and need other topics. The
page of the project shows them, those of the main working tree with what each
branch made of its own, and an agent that starts there is told to keep them up to
date. A topic also says what you have to decide on it, with `gypaete topic decide`
([below](#what-you-have-to-decide)). Once it is in
trial, it says what you have to try, with `gypaete topic try`.

**What is left behind.** An agent you started without Gypaete does not say that
it is done, and its worktree stays. The list says what is left there, whoever
worked in it and however it was merged:

- **Finished.** Everything that was committed there is in the branch of the main
  working tree, nothing is uncommitted, and nobody is seen at work. Two or more
  are one line, such as "12 merged", which a click unfolds. "Remove" asks once
  for all of them, with a box for each: nothing goes before you agree, and each
  is looked at again as it goes. The files that git ignores, such as builds or a
  `.env`, are not looked for, and go with the folder. A worktree where no commit was made yet is new,
  not finished, and is never in that line.
- **Left unfinished.** The line says how much, such as "2 commits, 1 file left",
  when nobody is seen at work and the worktree has no tab. "Take up" starts your
  preferred agent there, with a request that says what is left. You read it
  first and can change it, and Gypaete looks once more that nobody came back
  before it starts. Gypaete never offers to remove such a worktree: that
  is only in the menu of its line.

Somebody is seen at work when a program runs in the folder of the worktree, or
when something changed there in the last quarter of an hour. This is looked at
when the worktrees are listed, not in between. What cannot be seen is an agent
that works there from another folder while it only reads, thinks or waits; the
questions say so. A worktree that is locked or on no branch is left alone, and a
branch whose commits were squashed into one by hand counts as unfinished.
`gypaete worktree list` says the same in its last column.

The menu of the line of a worktree removes it with its tabs, once it has said
whether its commits are in the branch of the main working tree. The menu of a
repository forgets it. A repository whose folder was moved says so, and asks
where it is now. [architecture.md](architecture.md#worktrees) has the details.

## Agents

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/waiting-dark.webp">
  <img src="images/waiting-light.webp" alt="The list of the window: one agent waits for an answer, another one has a branch to review, two are at work. The question of the first one is in its terminal.">
</picture>

Agents run as their own programs in a real terminal, with the account or the
API key they already use. "Settings" shows which of Claude Code, Codex,
OpenCode and Mistral Vibe are installed, and lets you choose those the `+`
above the tabs offers and the one you prefer. Anything else that runs in a
terminal can be started too.

- **Status.** A session whose program is `claude` or `codex` shows what the
  agent is doing: idle, working, waiting, asking you something, or "turn over",
  with what it waits for or the first line of its last answer. In the list, a
  gold eye marks all that waits for you, and a check only what was said to be
  ready to merge. Lids that do not move are an agent at rest: half closed once
  its turn is over, wide open while nothing was asked of it yet. OpenCode and
  Mistral Vibe are started as plain programs, without a status.
- **Model.** The tab that is shown says which model its agent runs, as the
  agent names it: "Opus 5.5" for Claude Code, `gpt-5.6-luna` for Codex. A name
  such as `opus` stands for the version your Claude Code knows of, so an old
  one there means that Claude Code is to be updated. After `/model`, Claude
  Code tells the new one with its next tool call or at the end of its turn,
  Codex with the next request.
- **Notifications.** A desktop notification comes when an agent starts waiting,
  asks you something or finishes, unless you are looking at it, also while the
  window is closed. A click on it opens the session, and it goes away once it is
  out of date. The icon of the notification area sends them; without it the
  window does, while it is open.
- **Your files are not touched.** The agent is given its hooks on its command
  line. An agent you type yourself in a shell session is therefore not
  followed. [architecture.md](architecture.md#status-from-hooks) says how it
  works and what it gets wrong.
- **Two agents in one folder.** The window says so when a second one is opened
  where one runs.
- **What is used of your subscription.** Once Claude Code has answered once,
  a bar under the terminal shows, for each agent, the share used of its
  tightest limit: the five hours or the week, whichever is closer to its end.
  The gauge fills as it is used, and says so ("18% used"). The pointer on it
  gives both, when each starts again, and how long ago an
  agent said it. Nothing is asked of Anthropic: what is shown is what the last
  answer of an agent said, and a limit whose time has come is shown empty
  again. Your own status line of Claude Code is still shown; without one,
  Claude Code keeps an empty line at its bottom. Codex is not shown yet.

## Review and merge

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/review-dark.webp">
  <img src="images/review-light.webp" alt="The changes of a worktree beside the terminal of its agent, with a comment on a line, to be sent to the agent.">
</picture>

- **The changes** of a worktree are read file by file, beside its terminal or
  with all the room, against the branch of the main working tree.
- **Comments.** Click a line, or drag over several, and write. The comments are
  sent to an agent of the worktree at once, while it is at rest. This is for
  Claude Code only.
- **Commit.** What is left under "Not committed", in a worktree or in the
  main working tree, is committed from there: write the message under the
  heading and press Enter, or "Commit"; Shift+Enter starts another line. All
  the files listed there go in one commit, as they are on the disk, untracked
  ones included; a file that appeared since is left out. It is refused while
  an agent of that working tree is at work or waits for an answer. Your hooks
  and signing run, but nothing can ask you anything on a terminal. Nothing is
  pushed.
- **Ready.** An agent says that its worktree is ready to be merged with
  `gypaete ready "what was done"`. It is refused while something is not
  committed or while the branch of the main working tree has commits the
  worktree does not have. The line of the worktree then says so, until one of
  the two branches moves; the menu of the line does the same by hand. Claude
  Code and Codex are told of it when they start in a worktree; what your
  `AGENTS.md` or `CLAUDE.md` says about committing and merging comes first.
- **Ready, but it asked you something.** While its agent has not had your
  answer, the line, the bar above the terminal and the notification say
  "ready, but waits for your answer"; a click on those words above the terminal
  shows the question. Such a worktree never goes by itself: not with others
  unless you tick it, and not with "Merge once reviewed". You can still merge
  it, and the question of the merge then says first what you did not answer. It
  is as before once you answered and the agent has it, once you put the question
  away, or once the agent takes it back. `gypaete ready` tells the agent that
  its question is still open.
- **Reviewed by another agent.** When Claude Code says that its worktree is
  ready, a second Claude Code reads the change in a "Reviewer" tab of that
  worktree, on Opus. It was not shown the conversation of the first: it is
  given what you asked there, what its author says it did, the change, and
  the rules of `.gypaete/review` in the main working tree, if you wrote some.
  It writes nothing. What it finds blocking goes back to the author, which
  corrects it or says why not, three reviews at most; a point the author
  contests and the reviewer keeps comes to you at once. When its author then
  takes the main branch in and resolves a conflict, how it resolved it is
  reviewed on its own, and goes back to it once at most. The line of the
  worktree says "ready · being reviewed", then "reviewed · nothing blocks"
  or "reviewed · 2 points open", and you are notified once it is over, not
  before. While the reviewer reads, or its points are with the author, the
  line and the bar above the tabs show "Being reviewed" instead of "Merge":
  a click on it shows the "Reviewer" tab. "Merge" comes back once the review
  is over, and also as soon as nothing makes it go on: a reviewer that waits
  for you (a permission, the limits of the account), that ended without a
  verdict or that is gone. You can still merge at any time, from the menu of
  the line, "Merge without waiting for the review": its question says that
  the reviewer is stopped and what it found so far is lost, and the
  "Reviewer" tab closes with the merge. "Merge once reviewed", in the same
  menu, merges it by itself when the review ends well: nothing blocks, it
  does all that was asked, no test was removed or turned off, and
  `.gypaete/check` passes, as for worktrees merged together below. The line
  then says "Will merge". Anything else, or a new commit, spends that
  agreement, and the worktree waits for you as any other; "Do not merge once
  reviewed" takes it back. "Stop reviewing the work that is ready", in the menu of a
  repository, turns it off there, as does `gypaete repo review <name> off`.
  It uses the subscription of Claude Code. A reviewer can only run the usual
  test runners, such as `cargo test`, by their name: not a script of the
  repository.
- **What could go without you: a dry run.** For each worktree you merge, Gypaete
  notes whether it could have gone without you: only documentation, or only tests
  that were added, and nothing that blocks for its reviewer. The notification of a
  merge of several names them. Nothing is ever merged that way: the list, in
  `dry-run.jsonl` where Gypaete keeps its data, is there to decide later.
- **The review in words.** On a worktree that is ready, "Changes" above its
  terminal is called "Review", with a gold dot until you saw it as it is
  now. It opens on "In words", for someone who does not read code; "The
  code" is the other face. The page has the line of `gypaete ready`, its
  commits and which commit the second agent read; then marks for what git
  says (whether it goes with main, what it touches); what changes for you;
  what to look at before merging, in gold; what is good to know; and what
  Gypaete checked. Each thing has the mark of who says it: a seal for what
  Gypaete found out itself, an eye for the second agent, and quotation marks
  for the author, whose words are in italics, between quotes. "Have it
  fixed" on a point sends it, with what you wrote in the field at the bottom,
  to the agent of the worktree, while it is at rest; "It does not matter"
  folds it and keeps that you said so. The field sends what you write the
  same way, and "Merge" there asks to merge, as on the line.
- **The pictures of the window.** When a repository has an executable
  `.gypaete/pictures`, Gypaete runs it as soon as a worktree is ready, in
  the background and at the lowest priority, one drawing at a time on the
  machine: once at the commit of main the worktree starts from, in a folder
  of its data directory, and once in the worktree. The script writes one PNG
  for each scene of the window it knows, named by the scene, in the
  directory it is given. Gypaete compares the two sets to the pixel. The
  page shows one scene that changed, "Before · main" and "After · this
  commit", with what changed outlined, and the others behind "N more"; or
  it says in one line that the window looks the same in all its scenes, that
  it is being drawn, or why there are no pictures. The file
  `.gypaete/pictures-from` lists, a path a line, the files and folders the
  window is drawn from: a change that touches none of them is not drawn, as
  its window looks as in main, and what was drawn once is not drawn again.
  The pictures of the last five versions of main are kept. Here the script
  runs the tour of the window tests, on an invented project: 249 scenes.
- **Its card.** With `gypaete ready`, an agent gives a short card on its
  standard input, under the headings "For you", "How to see it", "What
  could go wrong" and "Not done", which `gypaete ready --help` explains to
  it. A card that is left out keeps the one given before.
- **What a change touches** is named by the file `.gypaete/areas` of the
  repository: each line is the start of a path and its name in words, such
  as `crates/gypaete-desktop/ the window`; the longest start wins. Without
  it, the page names the folders at the top.
- **Merge.** You merge, from the window, with "Merge" on the line. Its
  question gives, for each worktree, the first sentence of what changes for
  you, how many points are left to look at, in gold, or "Nothing to watch",
  and the pictures in one line, beside "Review" and "Last words", which lead
  to them, with a gold dot while you have not seen them; nothing has to be
  opened first. Comments you have not sent turn the
  button into "Review". One answer brings the branch of the main working tree
  forward, on your machine only, and removes the worktree with its tabs, and
  its branch unless you untick that. Then a bearded vulture comes for the
  bones. When the main branch moved on since, with Gypaete or with git, and
  without a conflict, the worktree stays ready: "Merge" then puts the two
  together and runs `.gypaete/check` first, as for several at once. Only one
  that conflicts, or a repository without that script, has its agent asked
  to take the main branch in.
- **Whose way a merge is in.** The line of a worktree that is ready says
  whether merging it now would make the agents at work elsewhere adapt: "in
  nobody's way", or "in the way of" the worktrees that would conflict with the
  main branch once it is merged, and not before. Its question says it too.
  Gypaete tries the merges with `git merge-tree`, as for several at once, and
  only knows what the others committed so far: what they have not committed,
  and two changes that merge without a conflict but break one another, it
  cannot tell. It is told and prevents nothing: merging early is the better
  way most of the time, as the agent at work has to take the main branch in
  anyway.
- **Merge by pull request.** "Merge by pull request", in the menu of a
  repository that has a remote, has GitHub merge its worktrees instead of this
  computer; `gypaete repo pull-requests <name> on` does the same. It needs
  `gh`, the program of GitHub, installed and signed in (`gh auth login`), and a
  repository that allows merge commits: what is missing is said when you choose
  it. "Merge without a pull request" goes back.
  - A worktree that is ready then has "Open pull request" where "Merge" was. It
    sends nothing yet: the panel beside the terminal shows, under "GitHub", the
    title and the text, which are the summary and the card of its agent, for
    you to change. It says where the branch goes and who can read it there. The
    button at the bottom sends it.
  - Its line then says how it goes: "#12 · checks running", "#12 · 1 check
    failed", "#12 · changes asked", "#12 · can be merged". "Show" opens its
    page: the checks, the log of one that failed, and what people say of it.
    GitHub is asked every five minutes while a window is open, with the
    remotes, and by "Refresh".
  - When checks failed and all of them are over, Gypaete tells the agent of the
    worktree by itself, with the end of the log, once it is at rest. Once the
    agent says that it is ready again, and its review ended well, its commits
    are pushed. This happens three times at most: then the line says that it is for
    you to look at. It is only done for a pull request that you opened from
    Gypaete.
  - A comment only goes to the agent when you send it, with "Send to the agent"
    or all at once. One from somebody who is not known to have rights on the
    repository is marked in gold: anyone can write on a public repository, so
    read it before you send it.
  - "Merge" comes back once GitHub says that nothing is in the way, and asks as
    usual. GitHub makes a merge commit, main moves here to what GitHub has, and
    the worktree is removed. The branch stays on GitHub.
  - These worktrees are left out of "Merge 2 together": GitHub tests them, not
    `.gypaete/check`. A review in progress can be passed over with "Show pull
    request", in the menu of the line.
- **Merge several at once.** When worktrees that are ready go together without a
  conflict, the line of the main working tree offers to merge them together. You
  agree once: they are put together apart, `.gypaete/check` runs on the result,
  and the main branch only moves if it succeeds. When it fails, a Claude Code is
  asked to repair. Where work is reviewed, a second one then reads what it
  repaired, and the page of the merge shows what it found: you only have to read
  the repair yourself when it left a point open or could not tell. "Merge without
  waiting" is there meanwhile. Without that script, nothing is merged together.
- **Which ones go.** The most of them that go together, whatever their order
  in the list: one that conflicts with two others that go together leaves them
  the place, even when it comes first. Of sets as large, the one of those that
  come first goes. They are merged in the order of the list. The line of one
  left out says what it conflicts with ("ready to merge · conflicts with
  zoom"), the main branch or all of them together, and says so also when no
  two go. Unticking a box in the question chooses again among the others.
- **One that waits for your answer** is in the question too, unticked, with what
  it asks; tick it to merge it all the same. When an agent asks something while
  the tests run, the merge stops once they passed and says who asked what:
  "Merge" goes on. It does not stop when the agent already has your answer.
- **When they all conflict.** When no two go together, the button says "Merge
  3 one after the other": the first that goes with the main branch is merged,
  then the agents of the others resolve their conflicts and each goes once the
  check passes, as below, without you coming back. After the first, two go
  that way at most; those left stay ready, or late, as usual. Unticking the
  box for those that conflict merges only the first.
- **Those that conflict, next.** The same question has a box, ticked: "Then
  merge those that conflict, once their agents resolved it and the check
  passes". Their agents are asked at once to take the main branch in, and those
  whose merge changes only the files that conflicted are merged by themselves
  if the check passes, for two rounds at most. Where work is reviewed, how each
  was resolved is reviewed first. One that did more, or whose resolution has a
  point that blocks, stays ready, and its line says why: you merge it. The notification names the files each
  agent resolved. This is for Claude Code only.
- **Push, pull and fetch** are in the window, with how far a branch is from its
  remote. The remotes are fetched every five minutes while a window is open;
  "Settings" stops that.

### What should not leave your computer

Before a merge or a push that you ask for in the window, Gypaete looks at what
it would add for passwords, keys, public IP addresses, e-mail addresses, home
directories and words of your own. It informs, and prevents nothing: the question lists what was found, with
its kind, its file and its line, never what it is, and the button says "Merge
anyway" or "Push anyway". A merge that would go by itself, as several at once or
once reviewed, waits for you instead.

The question of a push can come a while after your click, so it leaves the
keyboard to the terminal: only a click answers it. It is the same for a merge
you agreed to while it was still looked at, and that stops because of what came
of it. A push sends the commit that was looked at; if the branch got others
meanwhile, they stay here and a notification says so.

- **Who looks.** [Betterleaks](https://github.com/betterleaks/betterleaks), which
  the Nix package brings along, or else the one on your `PATH`. Without it
  nothing is blocked nor delayed: it is said once for each computer. It runs on
  your computer and asks nobody whether a key works.
- **What "found nothing" covers.** The question says who looked, by whose rules,
  and names files that were not read: those git shows as binary, and those
  Betterleaks passes over, as pictures, lock files and `node_modules`. A push that
  asks nothing says it in a notification only when it is unusual: a text or a
  document that could not be read, or something that would be told without the
  rules of the repository.
- **When it could not look**, as after an error, after 30 seconds, or with a
  daemon of before an update, it is said with the reason, and the question says
  how to turn it off for the repository. A push asks you first,
  except with such a daemon, where it goes and a notification says so. A merge
  you agreed to meanwhile stops at its question. One that goes by itself goes on,
  and its notification says so.
- **Words of yours**, as your name or your street, go in
  `~/.config/gypaete/private-words`, one on each line; an empty line, or one
  that starts with `#`, says nothing. They are looked for whatever their case, in
  the lines that are added, the names of all files, binary ones too, and the
  messages of commits, with or without Betterleaks. They are never shown, logged
  or put in a repository: a file whose name holds one is told without its name.
- **What is not worth telling.** A comment `betterleaks:allow` on a line has it
  passed over. A repository with a `.betterleaks.toml` or a `.gitleaks.toml` has
  its own rules followed; what they allow everywhere is allowed to those of
  Gypaete too. So is a `.betterleaksignore` or a `.gitleaksignore`. The question
  names these files when there are some. Private addresses and those of
  documentation are never told.
- **Another tool.** An executable `.gypaete/scan` runs instead of Betterleaks, in
  the main working tree, with commits as arguments, as `git log` takes them:
  `git log -p "$@"` shows what is added. It ends with 0 when it finds nothing,
  with 1 when it finds something, and with anything else when it could not look.
  Each line it prints is one thing it found, `path:line: kind`, without what it
  is. As the other scripts, only the one of the main working tree runs. It runs
  without a terminal and without asking: as soon as the question of a merge
  opens, at each push, and before a merge that goes by itself. It has the
  environment of the window, and `GYPAETE_REPOSITORY`; on another computer, that
  of its daemon.
- **Turning it off.** "Stop looking for leaks" in the menu of a repository, or
  "Settings" for all of them. Both are kept on your computer, not in the
  repository.

A scan is a help, not a proof: nothing found does not mean that nothing is
there. Commits you make, merge or push without Gypaete are not looked at.

[The setup of a project](#the-window) has two lines on it. "New ones do not get
in" says who looks before a merge or a push, or why nobody does, and names the
other means the project seems to have, as a workflow with Gitleaks, without
taking them for a proof. "None got in before" looks at all that leads to the
last commit of the main folder, only when you click, and also where the rest is
turned off. Passwords and keys are "to correct"; addresses, home directories and
your own words are only listed. What was found is kept until the daemon ends, and
says nothing of what is committed later. `.gypaete/scan` has the environment of
the daemon there.

"Send it to GitHub" and a new version that you put online do not look by
themselves: what they say of what leaves tells whether the history was looked at,
up to which point, and whether something was found.

## What agents ask you

An agent that needs a decision of yours asks with `gypaete ask`, and ends its
turn. Its line in the list turns gold and says what it asks. Go to it, by its
line or its tab, and its question opens to the right of its terminal, which
keeps the keys: the context, the choices and what the agent recommends, or a
document to accept. On another agent the question is not there, and what you
chose and did not send stays for when you come back. Once the agent has your
answer, the question goes.

Claude Code is told to ask only what is new, such as a behavior nobody asked for
or a whole screen, what is expensive to reverse or that other work rests on, and
what touches your data, your privacy, your money or what you would lose. It is
told to decide the details itself, such as where a button goes, its words or its
color, and to say at the end the few that matter. An agent can still judge
otherwise.

- **Closed** with its cross, Escape or Ctrl+Shift+Q, a question is not answered:
  a gold "Question" button stays above the terminal. It opens again with that
  button, the next time you go to that agent, or when it asks something new.
- **Over the changes**, or in a window too narrow for both, a question does not
  open by itself: the gold button shows it.
- **Several terminals on the screen**: the question is that of the one that has
  the keys.
- **What is no longer asked** goes. An agent can take back one of its questions
  you have not answered, with a reason, or ask another in its place: the new
  one says which it replaces, and starts empty. If you had begun to answer one
  that is taken back, a line under the tabs says so, and what you wrote is
  read on it, among what is over.
- **A document that changed** since it was asked, in a turn of its agent, is
  said so on its card: what you read is the text that was asked. Claude Code
  is told of it as its turn ends, and asks again.
- **All that waits for you**, in every project, is under the pill at the top of
  the list, which is only there when something waits: what you have to
  decide, the questions whose session was closed included, the agents that
  cannot go on, the points you follow, and what was answered, folded. A line
  leads to its agent, and opens its question. The pill says "3 to decide", and
  counts decisions only; without any, "1 stopped" when an agent cannot go on,
  and, when only points to follow are left, how many, without gold.

Your answer is given to the agent as a message once it is at rest, and you can
take it back until then. All of it is kept on disk: a question outlives its
conversation, its worktree and the daemon. Only Claude Code is told of the
command, and only it can be given an answer: for another agent, you copy it.

## What you have to decide

Not every decision is asked by an agent that is there to wait. In gold on the
page of all projects, and on that of a project for its own, "To decide" has:

- the open questions of agents;
- what the topics of a project say is yours to decide, a line of their file:
  `- Decide: Which quay comes first?`;
- the decision records of `docs/adr` whose status is still `Proposed`, in a
  repository that has that folder.

The same decision is there once: a question about a record stands for it, and so
does the line of a topic that links to it. Two questions about one record are
two. The gold number beside a project and the pill above the list count the
same. When two of your computers have the project, both are asked, as long as
they answer.

The main working tree counts, and so does each branch that is checked out: the
topics it is on, and all its records. A decision is settled as soon as one of
them no longer has what it had when they parted: a branch that took the line
out, or accepted the record, settles it before it is merged, and the main
working tree settles it for a branch that is behind. A branch that never had it
settles nothing. When git cannot tell, it waits. A question that was settled and
is asked again needs other words, or it is taken for the old one.

No more than 20 lines of a topic are shown, and 100 decisions of a repository.
The page says how many files or lines were left out, and when a repository could
not be read.

A question opens beside its agent. Anything else opens on a page: what it
changes for you, what is recommended and what happens if you refuse, when whoever
wrote it said so, or else what the record says in short, or what the topic is
for. "Accept" and "Refuse" are there when there is a record or a
recommendation, and "Answer in words" always. Up and down go from one to the
next, Escape goes back, and what you wrote stays until it is given.

Your answer goes to the agent that is on that topic, once it is at rest, with
the question and the recommendation as you read them, quoted as text of the
repository. You can take it back until then. It is given once, and also when no
window is open. If what you answered to changed meanwhile, it is not given: the
page says so, and asks you again. Without an agent, you are asked whether to
start one, and shown what it is asked first, your answer included; Enter goes on
to the end of it before it starts anything. An agent on a computer that does not
have the decision in its files is given the answer as it is.

Gypaete does not write in your files: the agent writes the answer down where it
was asked. The decision is out of the list while that agent is at work, also
when it waits for a permission or for a task it left in the background. If it
ends its turn without writing the answer down, or is gone, the decision waits
for you again, with what you wrote. So does a record when an agent asked you
about it and did not write your answer down. Only the computer where that agent
was at work is asked first whether it did, and for no more than ten seconds: if
it takes longer, the decision is back until it says otherwise.

`gypaete topic decide <topic> "<question>"` adds a line, with `--read` for a
document of the repository, and `--changes`, `--recommended` and `--refused` for
what helps you decide; `--undo` takes it out once it is answered. Agents that
start in a repository with topics are told of it, for what is important enough
to ask you. A line on a branch is seen when that branch is on the topic, or once
it is merged; the command says so when it is not seen yet.

## What agents explain to you

When you ask an agent to explain something and the answer needs a table, a
list or more than a few paragraphs, it writes it with `gypaete tell`, and its
terminal only says that it is beside. The sheet opens to the right of the
terminal, drawn as a question is, without gold: nothing waits for you, and
you answer in the terminal, as you would to any answer.

- **It opens by itself** when the agent on the screen writes it, or when you
  go to an agent whose last sheet you never saw. Over the changes, or in a
  window too narrow for both, it waits behind "Sheet", above the terminal,
  which has a dot while there is something you did not see.
- **Closed** with its cross or Escape, it stays behind "Sheet", and does not
  open by itself again until the agent writes something new. "‹" and "›" go
  through the sheets of that agent. One it writes again under the same title
  takes the place of the one before.
- **A question comes first**: the sheet is back once it is closed. A sheet you
  open with "Sheet" is over the question, which waits behind its gold button.
- **Its words are selected** with the mouse, and copied with Ctrl+C. The
  button at the top copies all of it, as the agent wrote it.

Titles, lists, tables, blocks of code, quotes, bold, italics and links are
laid out. The last hundred sheets of a project are kept on disk with the
questions; those of a closed session are under the pill, in "Sheets". Only
Claude Code is told of the command.

## Requests that are about something else

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/proposal-dark.webp">
  <img src="images/proposal-light.webp" alt="Above the terminal of an agent, a session that it proposes for another subject, with a button to start it.">
</picture>

When you ask an agent for something that has nothing to do with its work, it
passes it on with `gypaete propose` instead of mixing the two.

- If an agent is on that subject already, in another worktree, it is given your
  request once it is at rest: both worktrees show it above the terminal, and
  you can withdraw it until then.
  What cannot wait, because it changes the direction of that work or asks it to
  stop, is given to it after the step it is at. Its worktree then says what it
  was told. An agent can only ask another one to stop: it then ends its turn,
  and its files and its conversation stay. Stopping it by force, closing its
  session and deleting its worktree are for you alone.
- If a worktree is on that subject and has no agent, starting one there is
  proposed to you.
- Otherwise a session in a new worktree is proposed, made from what the main
  working tree has checked out.

**One agent for each topic.** An agent that proposes a session says which
[topic](#worktrees) it is for. When an agent, a worktree or another proposal is on
that topic already, here or on a paired computer that answers, the proposal is
refused at once: you see nothing of it. The agent that made it is told who is on
the topic, where and what they are at, and decides what becomes of what it
wanted: it gives it to that agent, goes on in that worktree, or leaves it there.
It closes no session and deletes no worktree: that stays with you.

The same holds the other way round. When you start an agent on a topic from its
card, with "Start several" or in auto-mode while a proposal for that topic
waits, the proposal goes away, and the agent that made it is told once it is at
rest, with the message it had written. If it cannot be told, because its session
is stopped or closed, the proposal stays, and says who is on the topic.

An agent can still propose a second one for a topic, when it says that it is on
purpose: the proposal then says who is on the topic already. The worktree you
start from the card of a topic belongs to that topic whatever you call it.

A proposal is shown at the top of the terminal of the agent that made it, as
wide as that terminal, under its bar: when several share a page, the others
keep all their room. While that terminal is not on the screen, its tab says
"proposes". You see the message the new agent would get, with the agent, the
model and the effort, which you can change, and [the computer](#two-computers)
when another has the repository too. Nothing starts until you click
"Start".
"Dismiss" tells the agent that proposed it that it will not be started, if it
is Claude Code. To say why, click "Reason" beside it and write it: Enter
dismisses with your words, which the agent is given as soon as it is at rest.
Without a reason it is not interrupted: it is told as its next turn starts.
A proposal waits until you start or dismiss it, also when Gypaete is
restarted or the computer is, or the session it came from is stopped: it is
then shown on the tab of that session. When that session is closed, it waits
in the main working tree of the repository, above all its terminals, and says
which worktree it came from. A request handed over waits for its agent the
same way.
Claude
Code and Codex are told of it when they start in a repository Gypaete knows;
only Claude Code can be handed a request.

## An agent without its terminal

**For Claude Code only.** Gypaete draws the conversation with an agent itself, as
a page in its own look, instead of showing the terminal of the agent. Without
"Draw the conversation" in "Settings", each Claude Code you start from then on is
in its terminal. This is new, and still being tried.

- **The page** has what you said, what the agent answers as it writes it, and
  what it does folded in one line, such as "Read 3 files, ran 2 commands". A
  click on that line shows each step, and a click on a step what it gave, or what
  it changed in a file.
- **The box below** takes what you write: Enter sends it, Shift+Enter begins a
  line. "Picture or file" adds some, and a picture can be pasted; to an agent on
  another computer, only pictures go. A "/" lists the commands of the agent.
  "Dictate" writes [what you say](#your-voice).
- **While it works**, what you send waits above the box until the agent reads
  it, after the step it is at, and "Take back" gives it back to you. Escape or
  "Stop" ends what it does; on the [page of its project](#the-window),
  only "Stop" does.
- **What it asks** is in gold above the box: a command to run, a file to change,
  a plan, a question. All that you would allow is there; of something long, how
  much is missing is said, and "Show all of it" has the rest. "Always allow" says
  the rule it writes. What you write in the box instead refuses, and tells the
  agent why.
- **The model, the effort and how much it asks** are under the box, and change
  from the next turn on. They start as in the terminal of Claude Code: what your
  settings say, and "Decides by itself" when they say nothing of it.
- **`/clear`** empties the page, as it does a terminal. What was there is not
  kept by Gypaete.

Before the first agent of a repository, Gypaete asks whether you trust its
files, as Claude Code does in its terminal. If you do not, the agent starts in
its terminal.

**From one to the other.** "Terminal", at the end of the tabs, has the agent go
on in its terminal, with all it remembers, and "Conversation" has it come back.
Both are also in the menu of its tab. The program is stopped and started again,
so it is refused while the agent is at work. What is said in the terminal
is not shown on the page afterwards, which says so; the agent does remember it.

The terminal is still needed to sign in, and for what is not on the page:
`/rewind`, `/status`, `/memory`, `/permissions`, `/resume`, a command typed after
`!`, your status line and the voice of Claude Code. An agent without its
terminal cannot publish artifacts either, while your connectors of claude.ai are
there. Files cannot be dropped on the page yet, nor is there a page on the phone.

`gypaete new --detached --conversation -- claude` starts one from a terminal. The
window shows it; `gypaete attach` only says that it does.

## Sessions that outlive the window

Sessions belong to a daemon that the first client starts and that keeps running
afterwards. Closing the window ends no session: the next window lists them all.
Each session has a process of its own that holds its terminal, so a session
also survives the daemon being stopped or killed, and comes back with the exact
screen it had.

**After an upgrade.** `gypaete daemon restart` replaces the daemon by the one of
the program that is installed now. The window and `gypaete list` say when the
daemon is another build than they are, and which sessions still run in a host of
another build than the daemon.

**After everything was stopped**, or after a restart of the machine, sessions
are listed as stopped, and nothing runs in them. A click on one starts it again,
as does `gypaete attach`, in a terminal that shows what it showed, history and
colours included:

- a session started as `claude` or `codex` goes on with its conversation;
- a shell is a new shell in the same directory;
- any other program waits for Enter before it runs again.

What ran inside a shell does not come back, a `claude` you typed there included,
and a terminal is only kept when its session ends in order: not after a power
cut. Closing a session forgets it.

## The icon of the notification area

The window starts an icon in the notification area of the desktop, which stays
when the window is closed: the eye of a bearded vulture, open while the daemon
runs and closed when nothing does. Its red globe grows with the number of agents
that work, and is largest when one waits for you. It blinks once in a while,
unless the animations are off in the settings.

A click opens its menu, which:

- opens the window, on a session that waits when one does, or hides the one that
  is open;
- restarts Gypaete as the build that is installed: the daemon, the icon and the
  windows. The sessions keep running;
- stops everything: the sessions are then stopped, and kept.

With [other computers](#two-computers) paired, it does so for all of them:
its globe counts their agents, its menu has a line for each of their sessions
that waits, and their notifications come here too, with the name of the
computer. An agent that waits on one computer is then told on each of those
that are on. A computer that does not answer is not counted, and tells what is
new once it is back. "Restart Gypaete" and "Stop everything on this computer"
leave the others alone.

`--no-tray` opens the window without it. It needs a desktop with a notification
area that speaks StatusNotifierItem.

## The terminal

- Text is selected with the mouse: a drag, a double click for a word, a triple
  click for a line. A drag past the top or the bottom scrolls and goes on
  selecting, the wheel scrolls without losing what is selected, and Shift with a
  click extends it to there. Releasing the button makes it the primary
  selection, which a middle click pastes, and Ctrl+Shift+C copies it to the
  clipboard, with what the screen does not show.
- Under a program that asked for the mouse, holding Shift selects, and keeps the
  wheel for the terminal's own scrollback.
- Shift+PageUp and Shift+PageDown scroll back.
- Programs can copy to the clipboard (OSC 52), ask for the mouse, and be told
  when the terminal gains or loses the focus.
- The font is the first installed one from a built-in list; `GYPAETE_FONT`
  chooses another.

## The command line

`gypaete` does the same from a terminal:

```sh
gypaete list         # the sessions, by worktree
gypaete new          # a session: `gypaete new --worktree fix/scroll -- claude`
gypaete attach 1     # session 1 in this terminal; Ctrl+\ detaches
gypaete close 1
gypaete project      # the repository you are in, at a glance; or `project <name>`
gypaete --help       # the other commands
```

Two clients can show the same session at once, and each scrolls back through its
history without moving the other.

## Your voice

What you say is written by the computer you are at, where you write: in the
terminal, whichever computer it is on, in the box of a conversation, in the
answer to a question, in a comment. Your voice is sent nowhere,
and is not kept unless you ask for it with `gypaete voice keep`, below.

- **Choose a model first**, under "Dictation" in "Settings": nothing is
  downloaded before, and nothing can be dictated. Each says what it is the best
  at, the computer it needs, what there is to download and the memory it takes
  while you dictate. A click downloads it, then chooses it. A click on the one
  that is chosen gives dictation up, and a right click on one that is there
  removes it.
- **Ctrl+Shift+Space** opens the microphone, and the same key or Enter closes it
  and writes what you said. Held while you speak, it writes when you let go.
  Escape forgets what you said. "Dictate", under the box of a conversation, does
  the same.
- **While it listens**, a red dot, the voice that is heard and the time are where
  the text will be. It stops by itself, and writes what you said where you said
  it, when you go to something else or to another window, and after five minutes.
- **You send it.** What you said is put where the cursor is, on one line, and
  never sent by itself: read it first.
- **The agent is told.** In a conversation, a message that you dictated and did
  not correct ends with "(Dictated: some words may have been misheard.)", which
  you see in it: the agent then wonders about a strange word rather than take it
  as it is.
- **Your corrections are learned.** When you put a word of code right in the box
  of a conversation before you send it, such as "worktree" for "or tri", it is
  written right the next time. Only words of code are learned: the usual ones,
  what looks like code, and the names of the directories of the project. What
  you put in its place has to look like what was heard: "push" for "commit"
  is a change of mind, and is not learned. Put the word back once, and it is
  forgotten. The pairs are kept on this computer, without the sentences they
  were in, and are under "Corrections" in "Settings", where a right click
  forgets one or all of them. What is heard in another way is learned apart.
- **Language** is that of your desktop until you choose another one, or have the
  model find it.

The first time, the model takes a moment to be loaded, while you speak already. It
stays in memory for ten minutes after the last thing you said. The names asked for
in a dialog, such as that of a branch, are typed.

`gypaete voice` has the same models in a terminal, and compares them on your
voice:

- `gypaete voice models` lists the models: what each is the best at, what it
  weighs, the memory and the computer it needs, how many words it gets wrong
  in French and in English, how fast it is.
- `gypaete voice try` compares three of them on your voice, or those you name.
  It says what is to be downloaded and asks first. Press Enter, speak as you
  do to an agent, press Enter again: you read what each wrote and how long it
  took, and say which was the best. Type `q` for the count.
- `--words crate,worktree` gives the words to expect, to the models that take
  some; there are some forty words of code by default. `--language` is the
  language of your desktop unless you say otherwise.
- `gypaete voice keep` shows sentences for you to read aloud, one by one, and
  keeps the recordings in `voice/sentences` of the data directory, on this
  computer only: delete that directory and nothing is left of them. Some
  sentences come with it in French; `--sentences` takes a file of yours, a
  sentence a line. Ended in the middle, it goes on where it was.
- `gypaete voice measure` gives these recordings to the models that are on this
  computer, or to those you name, and counts the wrong words of each.
- `gypaete voice corrections` lists what is put right by itself, and `gypaete
  voice forget` takes what was heard wrong, or `--all`.
- `gypaete voice download` and `gypaete voice remove` take the name of a
  model. The models are in `voice` of the data directory.

## Two computers

Two computers of yours, a laptop and a desktop say, can drive each other: each
lists, starts and types in the sessions of the other, in the window or from a
terminal.

Pair them once, in the window or in a terminal. In the window, a click on the
line under the list, "No computer paired" at first, opens the page
"Computers". Open it on both: on the same network, each lists the other within
some seconds. Click "Pair" on one: the other shows by itself that it is asked,
and both show six digits. If they are the same on both screens, say so on both;
anything else, or two minutes that pass, ends it and nothing is kept. Refuse a
request that you did not make: a computer chooses the name it shows, only the
digits tell.

A computer is seen only while its page is shown and it is *Open*. A computer
that you refused cannot ask again until you open the page again, and after three
requests without a yes none can.

Without a network in common, "Not on the same network?" shows for two minutes a
line to paste on the other computer, in the same place. In a terminal,
`gypaete pair` shows the line, `gypaete pair with gypaete-pair:…` on the other
joins it, and `yes` on both says that the digits are the same. `--name desktop`
chooses what this computer calls the other; by default, its host name.

```sh
gypaete --computer desktop list        # the sessions of the desktop
gypaete --computer desktop new -C /home/me/project -- claude
gypaete --computer desktop attach 3    # Ctrl+\ detaches
gypaete computer list                  # the paired computers, their versions, and whether this one accepts
gypaete computer accept off            # let nobody in, as in a café; this one still reaches the others
gypaete computer offline on            # no connection either way, nothing on the network
gypaete computer disconnect desktop    # refused both ways until `gypaete computer connect desktop`
gypaete computer forget desktop        # refused at once, its connections closed
```

A paired computer can do everything you can do here, its terminals included:
pair only computers that are yours. A path given to another computer is the
whole path there. On the same network they reach each other directly, on UDP
port 7393, which the firewall of each has to let through:

- on NixOS, `networking.firewall.allowedUDPPorts = [ 7393 ];`;
- with ufw, `sudo ufw allow 7393/udp`;
- with firewalld, `sudo firewall-cmd --permanent --add-port=7393/udp`, then
  `sudo firewall-cmd --reload`.

A firewall that closes this port often lets through the one by which computers
find each other: the other computer is then in the list, and does not answer. Gypaete says so,
with the lines above. When only one of the two lets nothing in, pairing still
works if you click on that one.

### From anywhere

When you pair them, Gypaete asks whether they reach each other from anywhere,
with yes chosen beforehand; for computers paired before, the page "Computers"
asks once. Say it on both. It is off until you do.

With yes, this computer stays connected to a relay all the time, at home too,
so that the others find it: a relay is a computer on the Internet run by
somebody else, number 0, who make iroh, for the public ones.

```sh
gypaete computer anywhere on|off
gypaete computer relays                # the relays, in order, and the one used now
gypaete computer relays set https://relay.example.org public
```

- They still go directly whenever they can. When they cannot, what they
  exchange goes through a relay: a computer on the Internet that both can
  reach. The page says for each "Connected directly" or "Connected through a
  relay", and at which relay this computer is.
- **What a relay sees:** the Internet addresses of your computers, their
  public keys, when they are connected, with which other one, and how much
  they exchange. Never what: it is encrypted from one computer to the other.
- The relays are the public ones of the company that makes iroh, the European
  one first; you need no account. The first of the list that answers is used,
  the next when it fails, and the first again once it works. A connection
  through a relay that fails is cut for a few seconds, and for up to half a
  minute when the two computers were at different relays. A relay of your own
  can be put in the list, on each computer; `public` stands for the public
  ones.
- **To use your own relay only**, put it alone in the list of every computer.
  A computer waits at the relays of its own list, but goes to that of another
  one to reach it: if the other still has the public ones, this one contacts
  them too. It never goes to a relay without encryption, nor to one that only
  another computer names and whose address is of a private network. A public
  name that leads to such an address is not noticed: it is still contacted.
- With "No", or while this computer is closed or offline, it contacts no
  relay: closed and away from home, it reaches the others only on the network
  it shares with them.
- **What a stranger can do:** nothing without being paired. Through a relay
  they get no answer from Gypaete, and so none of your addresses. Somebody who
  has the public key of your computer can still learn there whether it is at
  that relay, and when it leaves. Somebody who reaches one of its addresses
  directly is refused, but is most often sent the others first, those on your
  network included. The computers you paired have that key, and so do those
  you forgot, the relay sees it, and it is announced on the local network,
  with the addresses of your computer, while it lets others in.
- **A computer you forgot** gets no answer through a relay either: it only
  says that yours does not answer. It says that it was forgotten when it was
  connected at that moment, or when it comes directly.
- It costs some traffic also when nothing is done: some 75 to 110 MB a day,
  as measured with the European relay
  ([performance.md](performance.md#through-a-relay)). Think of it on a mobile
  connection.
- Pairing itself needs both computers on the same network, or one that
  reaches the other directly: through a relay, one that is not paired yet gets no
  answer.
- After an update, the link that runs may still be the earlier one:
  `gypaete computer anywhere on` says so and changes nothing until
  `gypaete daemon restart`. If you go back to a Gypaete from before relays,
  your answer and your list of relays are forgotten: no relay is contacted,
  and it asks you again once you update.

Once they are paired, the window of each shows the other too:

- A repository that both have, one with the same first commit, is shown once,
  under the name this computer gives it. Below the worktrees of this computer
  come the main branch of the other one, as soon as it is connected, and its
  worktrees, with its name at the end of their line. A click on that main
  branch offers a terminal or an agent there, as on the one of this computer. A
  repository only the other has is shown with its name beside.
- **Where an agent starts is yours to choose**, wherever the window starts one:
  a topic or several of them on the page of a project, auto-mode, the "+" of a
  repository, a task, a decision. The line "On" has this computer, chosen unless
  you change it, and each other one that has the repository; Tab goes from one
  to the next, except for a task, where you click. For what an agent proposes,
  it is in the menu of the arrow beside "Start", and the button then says "on
  desktop". The "+" of the tabs of a main working tree offers a terminal or an
  agent on the other computers too. The small arrow beside the "+" of a
  repository asks for a worktree on another directly.
- What is offered is what the chosen computer has: its agents, their models, and
  whether they can be drawn as a conversation. The work starts from the main
  branch of that computer; when it lacks commits of this one, you are told so
  first. A topic that computer does not have yet cannot be started there, and it
  says so. So does a computer that does not answer, that does not have the
  repository, or that has no agent.
- Some work stays on its computer: a new tab in a worktree, what is proposed for
  a worktree that exists, a topic or a decision that is only on a branch.
- A worktree is merged on its own computer, into the main branch there,
  whichever window asks: when its tests have to run first, they run there, and
  this window shows them, what comes of them, and "Merge", "Cancel" or "Ask an
  agent to fix it" as for its own. Several are merged at once from the window of their computer only.
- The main branches of a repository that both have follow each other while
  the two are connected: what is merged on one is there on the other a moment
  later, and nothing goes through a forge. When both merged while they were
  apart, the line of the main branch says so on each, "parted · 2 here, 3 on
  desktop", and "Join" merges the other into this one. With a
  `.gypaete/check`, the tests run first, and the main branch moves once they
  passed; without, nothing is tested, and it says so. An agent is started
  when the two conflict. In a terminal: `gypaete repo join <repository>
  desktop`. A main branch that cannot go forward, because a file that is not
  committed is in the way, says why, with "Bring forward" to try again.
- What the agents of every computer ask waits in the same panel, and
  [the icon](#the-icon-of-the-notification-area) tells of it; without the
  icon the window does, while it is open.
- A session has the size of the window you use it from. Open its tab, come back
  to the window, click in the terminal or type, and it has the size of the
  screen in front of you. A window that shows it elsewhere shows all of it
  meanwhile, in smaller characters if it has less room, and says "Has the size
  of another window. Click or type to use it here." That first click only
  takes the session: its program does not hear of it.
- Closing the tab of a session of another computer ends it there, as here,
  after a question that names the computer.
- While a computer does not answer, what it has stays, as it was last known,
  in italics. It is asked again when the link hears of it or starts again,
  when it connects to this one, or when you click on something of it. When it
  hangs up as it is asked what it has, the window says so: the Gypaete of the
  two are then most likely too far apart, and both need the same.
- Under the list, a dot says whether this computer lets the others in, and
  how many of those paired with it are connected now.
- A click on that line opens the page "Computers". This computer is one of
  three there: *Open*, the paired computers come in and this one reaches
  them; *Closed*, none comes in and this one still reaches them, without a
  relay; *Offline*,
  no connection either way and nothing sent on the network, until you choose
  another, also when the computer starts again. Below are the computers
  paired with it. The menu of each has "Disconnect", which refuses it both
  ways until "Connect", without pairing again, and "Forget", which
  asks first and is for good: only a new pairing, in front of both, brings
  it back. The other computer says which it was, disconnected, forgotten or
  offline, unless it was away when you forgot it and comes through a relay.
  When the link
  that runs is another build than the window, the page says so, and "Restart
  the link" starts the one of the window. Restarting the daemon replaces it
  too.
- The two need not be updated at the same moment. The page "Computers" says
  which Gypaete each computer has, and says so when one is behind or ahead of
  this one, or has the same version from another commit. Two versions with the same first two numbers, such as 0.3.0 and
  0.3.4, work together, less what is new in the later one; when these differ,
  update the one that is behind. What an older computer does not know how to do
  is said where you ask for it, with its version. `--version` says that of each
  program, with the commit it was built from.
- Putting worktrees together is of this computer only.

## From your phone

An application for Android shows what waits for you on your computers, and lets
you answer. It is built from this repository, with one command: see
[CONTRIBUTING.md](../CONTRIBUTING.md#the-application-for-android). The computer
stays where you work: nothing is started from the phone.

- **To pair it**, open the page "Computers" on the computer and choose "Pair a
  phone", or type `gypaete pair --phone`. On the phone, choose "Pair a computer"
  and point it at the code. Both show six digits: say on the computer that they
  are the same. The code serves once and lasts two minutes. Without a camera,
  "Copy the line" on the computer gives what to paste on the phone. A phone can
  be paired with several computers.
- **Away from home**, it reaches the computers that
  [are reached from anywhere](#from-anywhere), through the same relays.
- It opens on **what waits for you**, on all your computers: the agents that ask
  for a permission, their questions, and the work that is ready. Below are the
  projects, with the state of each agent, and the terminals.
- **An agent without its terminal**, which is how Claude Code is started unless
  you choose otherwise, is shown [as in the window](#an-agent-without-its-terminal):
  what was said, what it does folded in one line that a touch unfolds, and a box
  to write in. "Stop" is there while it works and nothing is written. What you
  send while it works is read after the step it is at, and can be taken back.
- **What it asks is in gold above the box.** "Allow once" is there when all of it
  is in sight: the whole command, or every line that changes in a file. When it
  is longer, "Read all of it" opens it over the whole screen, and it is allowed
  there once you went down to its end. What you write in the box instead
  refuses, and tells the agent why.
  There is no "Always allow" on the phone.
- The model, the mode, pictures and the list of commands are on the computer. A
  command can be written in full, such as `/compact`.
- **An agent in its terminal** is answered there, where all of the command is
  shown: the keys a phone lacks are under it, the numbers, the arrows, Enter,
  Escape. While it waits for such an answer, the box to write in is closed, so
  that what you write is not taken for a yes.
- **A question** has its choices, room for your own words, and the document to
  read first, as in the window.
- **Work that is ready** has its card and what the reviewer found. "Merge" is
  there when it was reviewed, no point is left open, its agent asks nothing and
  it has all of the main branch. Otherwise it says why, and it is merged on the
  computer. Nothing is pushed from the phone. Projects that merge by pull request
  are merged on the computer.
- A terminal takes the size of the phone while you use it there, and that of the
  window when you come back to it.
- **The phone is connected only while the application is on its screen**, and
  nobody can connect to it. So it does not tell you of anything while it is in
  your pocket: there are no notifications yet.
- **A paired phone can do what you can at the keyboard.** If you lose it, forget
  it on each of your computers, on the page "Computers" or with `gypaete computer
  forget <name>`: it gets in no more. "Disconnect" refuses it for a while.

## Settings and environment

- "Settings" under the list chooses the agents, and the title and the buttons of
  the window: those of the desktop, those of Gypaete at the end of the tabs, or
  none. It also [draws the conversation](#an-agent-without-its-terminal) with
  Claude Code, stops what moves, the fetch of the remotes, and the look for [what
  should not leave your computer](#what-should-not-leave-your-computer).
- The number of the version is under the list, and the end of "Settings" has it
  with the commit it was built from: a click on either copies both.
- An agent has the environment of its project, in the main working tree as in
  every worktree, when an `.envrc` makes it and `direnv` is installed. An
  `.envrc` you allowed in the main working tree is allowed in its worktrees
  while it is the same. When that file or the flake changes, the next command of
  a Claude Code that runs has the new environment.
- `--metrics` prints timing and memory statistics at exit, and `--bench-typing`
  types by itself to measure input latency. The results and the budgets derived
  from them are in [performance.md](performance.md).

## What is not there yet

- Showing text while an input method composes it, and the kitty keyboard
  protocol.
- Scrolling back in `gypaete attach`.
- The rest of [the known gaps](architecture.md#known-gaps).
