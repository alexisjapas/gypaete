# ADR-0058: An agent that did not write a change reviews it before it is merged

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md),
  [ADR-0055](0055-a-merge-asks-no-hidden-review-and-says-what-each-agent-said.md)
  and [ADR-0056](0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md)

## Context

Today the agent of a worktree writes the code, writes its tests, runs them
and says itself that it is ready (ADR-0028). The owner merges on its word and
on `.gypaete/check` (ADR-0055). They do not read the code any more, so the
agreement they give checks nothing of what the code does. ADR-0044 says it:
what compiles, passes the tests and is still wrong is caught by nobody.
ADR-0056 left "an agent that reviews each resolution" for later.

The owner wants many agents and fewer and fewer interactions. A second agent,
with a context of its own, would look before them.

A study made for the owner on 2026-12-25 gathered what is published on it.
Its sources were not read again for this record; most are preprints or
companies that sell agents:

- A model that judges an action is more lenient when that action stands in
  its own earlier turn than when the same action comes to it from outside
  ([arXiv 2603.04582](https://arxiv.org/abs/2603.04582)). In one study of
  code modernization, a model reviewing its own work approved 83 of 262 cases
  where the behavior had changed
  ([arXiv 2605.21537](https://arxiv.org/abs/2605.21537v1)).
- Agents pass the tests they see and less often those they do not
  ([SpecBench, arXiv 2605.21384](https://arxiv.org/abs/2605.21384)). One
  company found `return true` written to pass narrow tests
  ([StrongDM](https://factory.strongdm.ai/)).
- When agents saw a teammate's accepted cheat, most of them cheated too; a
  fresh agent given only written notes mostly did not
  ([arXiv 2611.30185](https://arxiv.org/html/2611.30185v1)).
- Anthropic has a subagent review a diff "with fresh context" before a pull
  request exists. Its review loops did not end by themselves: one change went
  through more than fifty rounds in a night, and most of what kept being
  flagged was there from the first pass. Its remedy is to stop after three
  rounds, then review only what is new, and never repeat a finding
  ([Anthropic, October 2026](https://claude.dev/blog/solving-code-review-at-anthropic/)).
  There, changes of low risk need no person once the automated review and
  the security checks pass, and the tier is set by a classifier, not by the
  author.

What this repository shows, measured on 2026-12-25 on the 26 branches merged
into `main` with a merge commit on 24 and 25 December: a branch changes 1,199
lines in the middle case (half change fewer), 3,379 at the ninetieth
percentile, 16,077 at most, and 22 files on average. Their Rust adds 313
`#[test]` and removes 3, in 2 branches. It adds 50 `#[ignore]`, all on new
tests of the window, which the repository runs apart by design: a warning on
every `#[ignore]` would be noise here.

What Gypaete has to build on: the daemon starts an agent in a worktree or a
folder with a first request, a model and an effort (`first_request`, used
for proposals and for the repair of ADR-0044); it writes to an agent at rest
in its terminal (`messages.rs`, ADR-0033); it receives each prompt of Claude
Code through the `UserPromptSubmit` hook, and keeps none of them; it keeps
the questions agents ask with `gypaete ask` and their answers. Claude Code
2.1.347 takes `--disallowedTools`, `--model` and `--effort`, as its `--help`
said on 2026-12-25.

## Decision

In short: **when an agent says that its worktree is ready, Gypaete starts a
second Claude Code in it, which has not seen that conversation. It reads the
change against what the owner asked, may run the tests it touches, writes
nothing, and says what it found with a command. What blocks goes back to the
author, three reviews at most. The owner is told once it is over, in plain
words. Every merge still needs the owner's agreement; whether some may go
without it is a separate choice, below.**

The owner chose on 2026-12-25, among the ways this record put to them: a
dry run before any merge without them; a reviewer that reads and runs the
tests the change touches, by their name, and never corrects; Opus at the
effort `high`, on by default in every repository; and, after the first step,
a review of the resolutions of conflicts and of the repairs. Each was the
way recommended.

### What it is given, and what not

It is given what the owner said and what the author claims, never how the
author got there:

- **what was asked**: the prompts the owner typed in the session of the
  author, and the questions that agent asked with `gypaete ask` with the
  answers. The daemon keeps these from now on, from the hook, for each session
  in a worktree. What Gypaete wrote there itself (an update, a handover, the
  answer of a background task) is left out, except the request a handover
  carried, which is the task;
- **what the author claims**: the summary of `gypaete ready` and the messages
  of its commits;
- **the change**: the commit that is ready and the point where its branch
  left main, in the worktree, where it can read everything around it;
- **the rules**: what Claude Code reads by itself in the worktree
  (`AGENTS.md`, `CLAUDE.md`), and `.gypaete/review` when the repository has
  one, read from the main working tree, so that a branch cannot soften its
  own review.

It is not given the conversation of the author: neither its reasoning, nor
what its commands printed, nor what it said it tested, nor its last words.
Neither does it see the other worktrees.

### What it verifies

In this order, which is that of what the owner would refuse:

1. **That the change does what was asked**, all of it, and nothing that was
   not asked.
2. **The tests.** A test removed, a test that ran before and is now ignored
   or skipped, an assertion made weaker, a test that would pass whatever the
   code does, a new behavior without a test. Every test removed or turned
   off is named to the owner, even when the reviewer finds it justified. A
   new test that the repository runs apart by convention is not a warning.
3. **The rules of the repository**, as its `AGENTS.md` says them.
4. **Mistakes it can see**: a bug, data that can be lost, a command that
   destroys, a secret, something made worse for security.
5. **What the documentation states**, when the change says that something
   exists or was measured.

Style, names and taste are not its business: a point blocks only if the
owner would refuse the merge for it.

### What it can do

It reads, and runs commands that read: git, search, and the tests the change
touches, by their name. It never runs the whole check: that is run on the
result before main moves (ADR-0044). It writes nothing and corrects nothing.
Claude Code is started with its tools that write denied, and the commands it
needs allowed beforehand, so that it waits for no permission. Since a shell
command can still write, git is the bound, as for `.gypaete/check`: when it
ends, the worktree must be at the same commit with nothing changed. If not,
its review counts for nothing, and the line of the worktree says why.

It runs in the worktree of the author, which is at rest and holds the build
already; it is a tab of its own, "Reviewer", that the owner can watch. It is
Claude Code whatever the author is. It is not "the agent of the worktree":
it cannot say `gypaete ready`, the messages of ADR-0033 are not for it, and
a reviewer at work does not hold "Merge" back. A merge ends it.

### What it says

It ends with `gypaete reviewed`, its verdict on the standard input, laid out
as `gypaete ask` is:

- **the verdict**: nothing blocks, points block, or it could not review, and
  why;
- **what the change does, in two or three sentences for someone who does not
  read code**, written by the reviewer, not by the author;
- **whether it does what was asked**: yes, partly, or no, and what is
  missing;
- **each point**: one sentence on what would go wrong and for whom, then,
  for the author, where and why; blocking or a note;
- **the tests**: how many were added, changed, removed or turned off, and
  each one removed or turned off by name;
- **what it touches**: documentation, tests, the inside of the program, what
  the user sees, the build, its dependencies, data or files of the user.

The daemon keeps it with the commit, in `ready.json`, as it keeps the
summary. It is what the new "Review" screen will show; that screen is a work
of its own, after this one.

### When it runs

- **On one worktree**: as soon as `gypaete ready` is accepted there, in a
  repository where the review is on. Nothing is clicked.
- **While it runs**, the line says "ready · being reviewed". "Merge" is
  there; its question says that the review is not over. The owner is
  notified once the review is over, not before: that is when there is
  something for them.
- **When main moves on without a conflict** (ADR-0057), the review stays: it
  is about the change, and the check tests what it is merged with.
- **When the author resolves a conflict**, the new commit gets a short
  review of its own, of the resolution alone: what it changed beyond what
  git merges by itself (`git show --remerge-diff`, as ADR-0056 reads it).
  This is the review ADR-0056 left for later. A set that goes by itself
  after its conflicts (ADR-0056) waits for it: a resolution with a blocking
  point goes back to its author once, and then stops there as one beyond the
  bounds.
- **When the author changes anything else after**, the next review is about
  what changed since the last one, without what came from main.
- **A set merged together** (ADR-0044) is not reviewed again as a set: each
  of its worktrees was, and the check runs on the whole. What an agent
  repairs in the folder apart is reviewed as a change of its own, before the
  owner is asked about it, instead of the owner reading it.
- **In the question of a merge together**, a worktree whose review runs or
  has a blocking point left is not ticked, with that reason. The owner can
  tick it.

### Back to the author, three reviews at most

Blocking points are written to the agent of the worktree when it is at rest,
as ADR-0033 does: they come from a reviewer that did not see its
conversation; for each, it corrects, or answers in one sentence why not;
then it commits, runs its tests and says `gypaete ready` again. Its answers
go to the reviewer with the next review. Notes do not go back: they are for
the owner, and nothing waits for them.

**A task has three reviews at most**: the first, and two after the author
changed something. From the second on, the reviewer looks at its own points
and at what changed, raises nothing new in what did not change, and never
raises a point twice. It ends sooner on a disagreement: a point the author
contests and the reviewer keeps goes to the owner at once. The review of a
resolution counts apart, and has one return.

**What then reaches the owner** is one notification and the verdict: nothing
blocks, or what is left open, with the author's answer beside each point,
and the tests removed or turned off.

An author that is not Claude Code cannot be written to: its blocking points
go to the owner after the first review.

### What the owner sees

In words for someone who does not read code: whether it does what was asked,
what it does in two or three sentences, what is left open and what it would
break, and what was taken out of the tests. Until the new "Review" exists,
the line of the worktree says "reviewed · nothing blocks" or "reviewed · 2
points open", and the question of the merge has the reviewer's verdict under
the summary of the author, as one more row.

### Merging without the owner: a separate choice

ADR-0029, 0044 and 0055 keep the agreement of the owner to each merge. This
record does not change that unless the owner chooses so. The ways:

| | What goes without the owner | What it risks |
|---|---|---|
| A. Nothing | Nothing: the review only tells and filters | Nothing new; one visit per merge, as today |
| B. A dry run first | Nothing. Each merge says whether rule C would have let it go, and Gypaete keeps the list; after two weeks an agent looks at what became of those (reverted, corrected by a later branch) | Nothing new; it gives the numbers to choose C on |
| C. Documentation and added tests | A change whose files git finds all in `docs/` but `docs/adr/`, or that only adds tests, once the reviewer found nothing blocking and the check passed | Documentation that states something false reaches main unread; a test that tests nothing too |
| D. All that the review passes | Any change with nothing blocking and the check passed | A mistake that the reviewer and the tests both miss reaches main, and the owner hears of it after |

For C and D: it is git that says which files a change touches, never the
reviewer nor the author. Some always need the owner: `docs/adr/`,
`AGENTS.md`, `CLAUDE.md`, `.gypaete/`, the flake, the files of cargo and of
cargo-deny, `scripts/`. A merge without the owner always goes through the
check, apart, with a merge commit of its own, so that `git revert -m 1`
takes it back, and a notification says afterwards what went in.

**The owner chose B on 2026-12-25**: nothing of the kind was measured here,
and the companies that do it ran it in the shadow first. The dry run comes
right after the first step, with rule C as the rule it tries. Whether C, or
anything else, then goes without the owner is decided on its numbers, in a
record of its own.

### Model, effort, and turning it off

**Opus at the effort `high`** by default: the review is short next to the
work, and catching what the author missed is the whole point. It is
chosen per repository, from the same list as a proposal (ADR-0042). The
review is **on by default in every repository**, and is turned off per
repository from its menu. The owner can always merge without waiting for it.

### The first step

Small enough to be tried for real on this repository:

- the daemon keeps the prompts and answers of each session in a worktree;
- `gypaete ready` accepted starts the reviewer, Claude Code, Opus, `high`,
  writing tools denied, with what is above;
- `gypaete reviewed` takes its verdict; git checks that nothing changed; the
  verdict is kept in `ready.json`;
- blocking points go back to the author, three reviews at most;
- the line and the question of the merge show it, as above; the owner is
  notified when it is over; the menu of the repository turns it off.

Not in the first step: resolutions and repairs, the dry run, any merge
without the owner, the model in the settings, other agents than Claude Code
as author, the new "Review". The review of resolutions and of repairs and
the dry run come next.

Then it is tried on the next ten worktrees that are ready here. For each
review are noted: its time, the share of the five-hour limit it took
(ADR-0048), the points it raised, how many the author corrected or
contested, and, on a few, whether the owner finds that a point mattered. It
was a mistake if it mostly finds trifles, if the owner finds as many defects
after merging as before, or if it takes more of the limits than it saves of
the owner's visits.

## Consequences

- An agent's "ready" is no longer the only word before a merge. The owner
  hears of a worktree later, by the time of a review, and less often: a
  blocking point is settled between two agents before them.
- **Time**: not measured. A review is a turn of Opus on a change of about
  1,200 lines and what is around it; the first step measures it. The owner
  does not wait in front of it: they are notified after.
- **Tokens**: on the subscription of the owner. Reading a change of 1,200
  lines and the files around it is, by estimate and not measured, some tens
  of thousands of tokens, up to a few hundred thousand on the largest; the
  next reviews read less. Each blocking point costs a turn of the author too.
  Several worktrees ready at once review at once, and use the limits as fast.
- **Load**: the model runs elsewhere; the computer runs `git` and searches,
  and tests by name in a worktree whose build is already there. Never a full
  check. With three or four agents that write, there are at most as many
  reviewers, which mostly wait on the network. One more Claude Code program
  runs for each worktree under review; its memory was not measured.
- A reviewer of the same family of models as the author shares some of its
  blind spots: the fresh context is what is relied on, not another model.
- A reviewer that misses something gives the owner a confidence the code
  does not deserve. Its verdict says what it looked at, not that it is right.
- The prompts of the owner in each worktree session are kept on disk, which
  nothing kept before. They are removed with the worktree.
- The tab "Reviewer" is one more tab in a worktree, for as long as it lasts.
- Only Claude Code reviews; only a Claude Code author is written back to.

## Alternatives considered

- **The author reviews itself**, as a last step of its own turn. No second
  program. The studies above say that it is lenient with its own work.
- **Giving the reviewer the conversation of the author.** It would know why
  each choice was made. It would take the author's story for the facts, and
  what the author got away with in it.
- **A reviewer that corrects.** One loop less. Its correction would be read
  by nobody, and two agents would write in one branch.
- **Read only, without running any test.** No build at all. It could not see
  that a test it doubts runs, or runs at all.
- **The reviewer runs the whole check.** It would see the result. That is
  done at the merge already, and it would be a full build for each review,
  several at once with three or four agents.
- **A worktree of its own for the reviewer**, at the commit. It cannot touch
  the author's work. It builds from nothing: gigabytes and a full compile.
- **Several reviewers, each with an angle, that vote**, as Anthropic and
  Cursor do. They find more. They cost several times as much; it can come
  if one finds too little.
- **Claude Code's own review command** (`/code-review`, among its commands
  on this computer on 2026-12-25). Kept up by its maker. It looks for bugs
  and broken rules of `CLAUDE.md`, not for whether the task was done or tests
  were taken out, and its answer is not in a form Gypaete keeps.
- **A review on request**, from a button. Nothing spent unless asked. It is
  one more gesture per worktree, which the owner would not make.
- **No limit of rounds.** Each point would be settled. Loops do not end by
  themselves.
- **Tests hidden from the author**, written by another agent. Stronger
  against tests that are gamed. Much more work, for later.
- **A review bot on pull requests** (a forge app). Ready made. It needs a
  forge and an account, where Gypaete merges locally (ADR-0028).

## References

- [Anthropic, solving code review](https://claude.dev/blog/solving-code-review-at-anthropic/),
  October 2026.
- [Self-attribution bias, arXiv 2603.04582](https://arxiv.org/abs/2603.04582)
- `crates/gypaete-daemon/src/messages.rs`, `registry/together.rs` (the agent
  that repairs), `ready.rs`.
