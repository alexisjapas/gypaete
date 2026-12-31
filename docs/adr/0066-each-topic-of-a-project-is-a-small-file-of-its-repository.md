# ADR-0066: Each topic of a project is a small file of its repository, and what is live is never written there

- Status: Accepted
- Date: 2026-12-31
- Amended: 2026-12-31, by the [theme and the needs](#amended-on-the-day-it-was-accepted-themes-and-needs)
- Refines: [ADR-0010](0010-worktree-model.md),
  [ADR-0018](0018-git-is-the-record-of-worktrees.md) and
  [ADR-0038](0038-a-request-goes-to-the-agent-on-its-subject.md)

**In short.** A topic is something a project works on for a while: a feature,
a look, a study. Each one has one small text file in the repository,
`.gypaete/topics/<name>.md`, that a person reads as it is: a title, a few lines
(kind, stage, whether it is meant to last, theme, what it needs, branch), what
it is for, and its steps as a check list. Agents keep it up to date, in the same commits as the
work. What Gypaete can see by itself, who works on it now, on which computer,
whether it is being reviewed, ready or merged, is never written in it. A
finished topic stays, folded, until the milestone it was part of is closed;
its file is then deleted, and git keeps it.

## Context

The owner wants Gypaete to be the place where they run all their projects
(said on 2026-12-30 and 31). For each project they want to see its topics, at
which stage each one is, whether it is a prototype to throw away or something
meant to last, and which agents and branches work on it.

What exists today:

- Gypaete knows sessions, worktrees and branches. A worktree is a task
  (ADR-0010) and is gone once merged. Nothing says what several tasks, one
  after the other, are for, nor what is left to do once they are merged.
- Each project of the owner has a roadmap written by hand, each in its own
  way and one of them in French, from 500 to 1,800 lines. They say why and in
  which order. No program can read from them where a topic stands.
- `.gypaete/` in a repository already holds what the project tells Gypaete:
  `check`, `areas`, `pictures`.

What the owner asked for:

- What lasts is in the repository, versioned with the work it is about.
- Not one shared file: the index of the decision records, kept by hand, was in
  12 of the 24 merges that conflicted, measured here on 2026-12-24, and was
  replaced by a script since.
- Not one file for each event either: too many files.
- Most of the projects are public: nothing sensitive may be in it.
- The owner does not read code, and friends who are not technical should be
  able to use it later: plain files, no ceremony. Agents write them, not the
  owner.
- An agent hands a request over to the one that is on the topic already
  (ADR-0038), rather than two agents working on the same one.

## Decision

### One file for each topic

`.gypaete/topics/<name>.md`, in the repository, committed like the rest. The
name is short, in lowercase letters, digits and hyphens. It is what commands
and branches call the topic, and it does not change when the title does.

```markdown
# The page of a project

- Kind: feature
- Stage: development
- Meant to last: yes
- Theme: Following projects
- Needs: topics
- Branch: project-page

See at a glance where a project stands without asking each agent.

## Steps

- [x] Choose between drawings
- [ ] The page in the window
- [ ] Try it for a week

## What is left

Which of the drawings also works on a narrow window.
```

- **The title** comes first, after `# `.
- **A few lines** follow, in any order, each `- Name: value`: `Kind`, `Stage`,
  `Meant to last`, `Theme`, `Needs` and `Branch`. Only the stage is required. These names and values are in English in every project,
  so that a program can read them. The title, the steps and the text are in
  the language of the project.
- **What it is for**: a few sentences.
- **The steps** are the check list of the file, under any heading. A line
  that is indented is a detail of the step above it and is not counted.
- **The rest** is free: what is left, what was decided, links to the decision
  records or to the roadmap.

It is Markdown, so a forge and any editor show it as it is meant to look.
Gypaete changes only the line it was asked to change, and keeps all it does
not know, other `- Name: value` lines included. A file with a mistake is still
read, and the mistake is said with its line.

### Kinds and stages, few of them

**Kinds**: `feature`, `look` (how something looks), `fix`, `study` (to find
something out), `maintenance`. "Design" is not a kind, because it is a stage.

**Stages**, in the order a topic goes through them; it can skip some:

| Stage | What it means |
|---|---|
| `idea` | Wanted; nothing is decided |
| `design` | Being thought through: drawings, a decision record |
| `prototype` | Something rough is being made, to learn from |
| `development` | Being built for good |
| `trial` | It is in the project, and is being tried in real use |
| `shipped` | Finished |
| `paused` | Put aside, to be taken up again; the text says why |
| `dropped` | It will not be done; the text says why |

`trial` is there because much of this project is in that state: merged, and
not yet known to be good. "Review" is not a stage, see below.

**Meant to last** is `yes` or `no`, and is about the topic, not about its
stage: a prototype can be the start of something that stays. Without the line,
nobody said yet.

### Amended on the day it was accepted: themes and needs

The owner asked on 2026-12-31 to see the roadmap as a graph, by thematic
branches, with "the features but also the links, and so what is missing before
a feature can be developed". Nothing in a file said either. Two lines were
added, both optional:

- **`- Theme: Review`**: the part of the project the topic is about. One for
  each topic, in free words, in the language of the project. Topics with the
  same words are shown together, whatever their capitals. There is no list of
  themes to keep.
- **`- Needs: second-review, link`**: the topics that have to be there before
  this one can be done, by the names of their files. It is about what cannot
  be done otherwise, not about an order of preference.

What is read from them:

- **A need is met when main says that the topic it names is in `trial` or
  `shipped`.** What a branch says is not in the project yet. A topic that is
  `paused` or `dropped` does not meet a need, and what needs it says so.
- **What is missing before a topic** is all that it needs and that is not met,
  with what those need in turn, in the order to do them in.
- **A need that names no topic is taken as met.** The files of what is finished
  are deleted when a milestone is closed, and topics that are still open may
  name them: to call them missing would be false, and would stay so for ever.
  The price is that a name with a mistake in it is taken as met too. So it is
  never silent: `gypaete topic check` reports the line, the page of the project
  says "without a file", and `gypaete topic needs` refuses to write a name that
  has no file. Closing a milestone includes taking the names of the deleted
  files out of the lines that `check` reports.
- **Topics that wait for each other**, and a topic that needs itself, are
  mistakes that `check` reports. They are read all the same: each need is
  followed once.

A theme and needs are changed with `gypaete topic theme` and `gypaete topic
needs`, or by hand.

### What Gypaete finds out itself is never written

Being reviewed, ready, merged, late, in conflict, the last activity, which
agent works on it and on which computer: the daemons know, and it changes too
often. Written in a file it would be false an hour later, and it would tell
the public of a repository about the computers of its owner.

**Progress is "3 steps of 5" and nothing else.** No percentage: an agent would
make it up. Without steps, no progress is shown.

### How work is tied to a topic

1. A branch works on the topic that has its name (`feat/scroll` is
   `feat-scroll`). This is the usual way: name the worktree after the topic,
   and there is nothing to write.
2. A line `- Branch: <branch>` in the file of a topic says that this branch
   works on it too. There can be several such lines, and one branch can be
   named by two topics.
3. Otherwise the branch has no topic. Nothing is refused or asked: the page of
   the project shows it apart, as work without a topic. A small fix needs
   none.

A branch that does not exist any more is not shown, so nobody has to clean
these lines.

### When the file is not the same on main and on a branch

The file goes with the work: the agent changes it on its branch, in its own
commits, and main gets both in one merge. In between:

- **The file of the branch counts for its own topic**, when the branch changed
  it since it left main. It is read in the folder of the worktree, or in the
  last commit of a branch that has no worktree. Every other branch only has an
  older copy, which is not looked at.
- **On a branch, the stage says what will be true once it is merged.** So
  `trial` or `shipped` on a branch that is not merged is shown as "in
  development, then trial once merged". Nobody has to come back after the
  merge to change a word.
- **With two branches on one topic**, the steps of each are shown under its
  name. They are not added up.
- **A topic that is only on a branch** is shown, as not in main yet.
- A topic with no branch that changed it is what main says.

### Finished topics

A topic that is `shipped` or `dropped` stays where it is, and lists show it
folded: "12 finished". When a milestone or a version is closed, the files of
the topics finished in it are deleted in one commit, as part of closing it.
What they did is by then in the documents of the project, and git keeps the
files. Nothing deletes one by itself.

### Privacy

A topic file is as public as the repository. It holds what is about the
project and nothing else: no name of a computer, of a session or of an
account, no address, no path of a home directory, no private note. Gypaete
says so in its help, and `gypaete topic check` reports what it can recognise:
paths of home directories and mail addresses. It cannot recognise the rest:
whoever writes is responsible for it. A name of a branch is public as soon as
the branch is pushed.

**A project that does not want them in its repository** has none. Gypaete then
shows its sessions, worktrees and branches as today. Keeping topics outside of
the repository, for a private view of a public project, is not offered now:
it needs a place that all the worktrees of a repository share and a way to
the other computers, and no project of the owner asks for it yet.

### What is built first

The format, in a crate of its own that needs neither the daemon nor a window,
and `gypaete topic`, which works on the files of the folder it is typed in:
`list`, `show`, `new`, `stage`, `step`, `theme`, `needs`, `branch`, `check`.
Reading the topics of every branch, showing them on the page of a project and
telling agents of them when they start came once the owner had accepted this
decision, on 2026-12-31.

## Consequences

- What is planned, under way and finished is read in one place, by people,
  agents and Gypaete, without the network and without an account.
- Two branches conflict on a topic only when both work on it, which is what
  should not happen: the conflict then tells something true.
- The files are only as true as the agents keep them. Changing one is one more
  thing to do with each piece of work, and some will forget. Two things make
  it show: a branch at work whose topic did not change, and a topic in
  development that no branch works on. Neither is built.
- A topic says it is finished only once its branch is merged. A change of
  priority or an idea that comes with no work needs a small commit on main.
- One file for each open topic, and those of the last milestone. Here that is
  eight today. A project that never closes a milestone keeps them all: a
  hundred files of one kilobyte, folded, which is untidy and harmless.
- The roadmap of a project stays: it says why and in which order. A topic says
  where one thing stands, and can link to it. The two can contradict each
  other; the stage of a topic is then the one to believe.
- Six names and their values are now a format that others may write by hand.
  A value that an older Gypaete does not know is shown as it is written.

## Alternatives considered

- **One file for all topics.** One thing to open, and the order of the topics
  could be in it. Every branch that moves its topic changes it, next to the
  lines of the others: this is what the index of the decision records did.
- **One file for each event** ("step 3 done"), added up when read. Two
  branches never conflict, even on one topic, and the history is there without
  git. It makes hundreds of files that mean nothing one by one, and no one can
  read where a topic stands without a program.
- **Git notes, or a ref of its own** (`refs/gypaete/topics`). The files of the
  project stay untouched, and a change needs no commit on main. A forge does
  not show it, a clone does not fetch it unless told to, a person cannot open
  it, and it does not go with the work: a branch that is dropped would leave
  its progress behind.
- **GitHub issues.** Made for this, with comments, a page and an application
  for the phone, and known by everyone. They need the network, an account and
  one company, and agents would need its credentials. They do not go with a
  branch: an issue says "done" before or after the merge, by another hand. A
  topic can link to an issue.
- **Syncthing, or another shared folder.** Every computer has the last state
  within seconds, with nothing to commit. Two computers that change a file
  while apart get two copies to sort out by hand, it is one more program to
  install on each, and it says nothing of which branch the state is from.
- **In the data directory of the daemon, exchanged over the link of
  [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md).**
  Private, changed without a commit, and always the latest while the computers
  are connected. It is lost with the computer, someone who clones the project
  sees nothing, a computer that is off keeps what it knows for itself, and
  Gypaete would have to settle the conflicts that git settles already. It is
  the right place for what is live, which is why that stays there.
- **A header between `---` lines (YAML)**, as many tools have. Every language
  has a parser for it. It is a second syntax with rules of its own for quotes,
  colons and indentation, which people who edit by hand get wrong. The records
  of this directory already have the list used here.
- **For finished topics: one file of all that is done.** The folder only has
  what is open. Each branch that finishes something adds a line at the same
  place, which conflicts, as the index did.
- **For finished topics: deleting the file with the last commit of the work.**
  Nothing ever piles up. What was finished this month could then only be found
  in the history of git, which the owner does not read, and Gypaete could not
  tell a finished topic from one that never was.
- **For finished topics: a folder `done/`.** The same files, moved: one more
  thing to do, and two places that can contradict each other, the folder and
  the stage.

- **Links written on both sides, or in one file of links.** A link in the topic
  that is needed too ("opens the way to") would be true twice and changed twice;
  one file of links would be changed by every branch. What a topic opens the
  way to is found from the needs of the others.
- **For a need without a file: calling it missing.** A mistake in a name would be
  seen at once in the graph. Every milestone that is closed would then make
  topics that can start look as if they could not, until someone corrects each
  line.

## References

- [ADR-0009](0009-git-and-github-through-clis-behind-traits.md), for GitHub
- [ADR-0053](0053-each-computer-merges-into-its-own-main-branch.md): until the
  main branches of two computers follow each other, the topics of main reach
  the other computer through the remote, as the work does
- The roadmap, [what comes next](../roadmap.md#next-in-this-order)
