# ADR-0070: Auto-mode starts topics in batches that merge without conflict, and merges them into main

- Status: Accepted
- Date: 2027-01-01
- Refines: [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md),
  [ADR-0053](0053-each-computer-merges-into-its-own-main-branch.md),
  [ADR-0056](0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md),
  [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md) and
  [ADR-0066](0066-each-topic-of-a-project-is-a-small-file-of-its-repository.md)

**In short.** The owner ticks topics. Gypaete groups those that should merge
without a conflict, nine at most, starts an agent on each, and has the work
reviewed and tested. What passes goes into main without the owner. The
worktrees are then removed. "One batch" stops there. "Keep going" starts the
next batch, until nothing that is ticked can start. One computer leads: the one
where it was turned on.

## Context

Today an agent is started on one topic at a time, from the page of the
project, and each merge needs the owner's agreement (ADR-0058, which kept this
until a dry run gave numbers; on the computer where this was written there are
none yet).

The owner asked on 2027-01-01 to start all the topics that can go at the same
time, and for an auto-mode that goes through them in batches, so that the work
moves on fast. They chose the same day:

- what is finished goes into main when the tests pass and the review finds
  nothing that blocks. They were told that a mistake both miss gets there
  without them;
- only the topics they ticked are taken. On an idea, the agent first prepares
  the decisions and asks them;
- one computer leads the auto-mode of a project;
- batches are made by what merges together, nine topics at most. Accepting this
  record, they asked to be able to set a smaller number;
- two ways to run it: one whole batch, merged and cleaned up, with a check that
  the topics and the roadmap were brought up to date; or batch after batch.

**How often branches conflict here**, replayed with `git merge-tree` on
2027-01-01, on the merges that lead to main since 2026-12-24:

- 61 of 152 merges conflicted, 46 of them in something else than Markdown;
- of the 36 pairs of branches that can still be compared, neither holding the
  other, 12 changed a same file that is not Markdown by 20 lines or more each:
  10 of these conflicted there. Of the 24 others, 1 did;
- taking the 47 branches merged into main one after the other, by twelve, and
  keeping those that share no such file, gave sets of 2, 7, 6 and 5.

The pairs are few, and the files were known since the work was done. Before it
starts, they can only be foreseen, which will be less exact.

## Decision

### Rules are followed by the daemon, not by an agent

The daemon of the computer that leads keeps the list of ticked topics, the
batch under way and its step, on disk, and goes on from there when it is
replaced. It acts on events, as for a merge together. An agent is asked for
what needs judgement: foreseeing, writing, reviewing.

### How a batch is made

1. A topic can go when it is ticked, nobody is on it, and main has all that it
   needs (ADR-0066).
2. Before each batch, a Claude Code that can write nothing reads these topics
   and the code, and says for each which files it would change by more than a
   few lines. It is asked again for each batch, since the code has moved on.
3. The daemon takes the largest set where no two topics share such a file,
   nine at most. The owner can set a smaller number for each project. Markdown
   does not count: its conflicts are small, and agents resolve them. The files
   that branches already at work have changed are taken.
4. A topic whose files could not be foreseen goes alone.

The same grouping is what "Start several", on the page of a project, ticks
first. There the owner can tick otherwise.

### What happens in a batch

- Each topic has its agent, its worktree and its review, as today.
- **A topic that waits for the owner holds nobody back.** The batch is merged
  without it, and it joins the next one once it is ready. So does one whose
  review still blocks after three rounds.
- Once the others are ready and reviewed, they are put together and
  `.gypaete/check` runs on the result (ADR-0044). Without that script, or with
  the review turned off, auto-mode cannot be turned on.
- A conflict that was not foreseen goes back to the agents, with the bounds
  of ADR-0056. When the check fails, an agent repairs, and its repair is
  reviewed.
- Main then moves, with one merge commit for each topic, so that `git revert
  -m 1` takes one back. Nothing is pushed.
- The worktrees are removed with what was built for them, as after any merge.

### What is verified before a merge

- By the daemon: the branch changed the file of its topic, and `gypaete topic
  check` finds nothing wrong in it.
- By the reviewer: the stage and the steps say what was really done, and the
  roadmap and the guide follow. What does not is a point that blocks, and goes
  back to the author.

After the batch, a notification says what went in, what stayed out and why.

### What still waits for the owner

- A topic whose agent asked something that is not answered (ADR-0068), a
  decision record that is still proposed included.
- A merge where something that should not leave the computer was found.
- A change to what guards the merges themselves: `AGENTS.md`, `CLAUDE.md`, and
  `.gypaete/` except `.gypaete/topics`. An agent that could change the check or
  the rules of the review without being seen would make both worthless.

ADR-0058 listed more files that always need the owner, such as the
dependencies and the scripts. In auto-mode these go with the rest. Outside of
auto-mode, every merge needs the owner's agreement as today.

### How it stops

- "Stop after this batch", and "Stop now": nothing more is started or merged,
  and the agents at work finish what they are on.
- By itself, when nothing ticked can start, when a batch merged nothing, or when
  the check still fails after a repair. It says which.
- Close to a limit of the subscription (ADR-0048), no batch starts before the
  time at which that limit starts again.

Auto-mode gives agents no more rights than they have: one that asks for a
permission waits for the owner, as today.

### Several computers

The computer where it was turned on leads. It is refused while another computer
that answers leads the same project. In the first step all the agents run on
it. In a second one it also starts some on the others; how their branches come
back is for a record of its own, as ADR-0053 merges each worktree where it is.

If the computer that leads is off, nothing new starts.

## Consequences

- ADR-0044 no longer holds here: main moves with work the owner did not see.
  What they agreed to is the list of topics and these bounds.
- A mistake that the tests and the reviewer both miss reaches main, and the
  next batch is built on it. Taking it back is easy only until then.
- What is merged is in `trial`. Topics that wait to be tried by the owner pile
  up faster: there are 13 on 2027-01-01.
- Up to nine agents, then as many reviewers, use the limits of the subscription
  and the computer at the same time. Neither was measured with nine.
- On this repository many topics touch the same large files, so that batches
  will often be smaller than nine. Splitting these files makes them larger.
- Foreseeing costs a turn of an agent for each batch. When it is wrong, the
  cost is a conflict to resolve, not a wrong merge.
- Two computers that do not see each other can both lead a project, and do the
  same topic twice. The main branches then part, and are joined on request
  (ADR-0053).
- What is kept is new data on disk, and new messages between the window and the
  daemon. An older daemon has no auto-mode, and the window says so.

## Alternatives considered

- **Stopping at "ready", for the owner to merge.** What was recommended: no
  merge unseen. Topics that need another one wait for a click. The owner chose
  speed.
- **Merging into a branch apart**, accepted as a whole later. Main stays clean.
  It is a large set to judge at once, and a topic that is refused takes with it
  those built on it.
- **Three agents at a time, each replaced when it ends.** Lighter. It ignores
  what conflicts, and the owner wants whole batches.
- **Only the needs of the topics, without foreseeing files.** Nothing to ask an
  agent. With 40% of merges in conflict, the time would go into resolving them.
- **Writing the files in the topic.** Seen by all and asked once. It would be
  false as soon as the code moves.
- **An agent that leads the others.** It could adapt. The
  [ideas](../ideas.md#an-agent-that-organizes-the-others) say why not.
- **Each computer with its own list**, or computers that agree among
  themselves. The first leaves the sharing out to the owner; the second is much
  longer to build, and still fails when they do not see each other.
