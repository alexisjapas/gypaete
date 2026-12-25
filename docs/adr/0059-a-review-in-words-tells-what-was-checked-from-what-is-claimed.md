# ADR-0059: A review in words says what changes, shows it, and tells what was checked from what is claimed

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md),
  [ADR-0036](0036-the-changes-are-beside-the-terminal.md),
  [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md) and
  [ADR-0055](0055-a-merge-asks-no-hidden-review-and-says-what-each-agent-said.md)

**In short.** On a worktree that is ready, the button "Changes" above the
terminal becomes "Review". It opens, where the changes open today, a page in
words with two faces: "In words" first, then "The code", which is the view of
ADR-0032. The page says what changes for the user, shows the scenes of the
window that changed, before and after, drawn by Gypaete, says what could go
wrong, and what a second agent found. Every sentence says who stands behind
it: Gypaete, which checked it; a second agent, which did not write the change;
or its author, whose words are in italics. The question of a merge has one
line of it for each worktree. Nothing of it is a step: "Merge" never waits
for it.

## Context

The owner wants many agents and fewer and fewer interactions. They say of the
code that it cannot be read, so the changes file by file (ADR-0032) tell them
nothing, and since ADR-0055 they merge on the word of the agent and on
`.gypaete/check`. What was agreed on 2026-12-25 is a view that says, before a
merge: what changes for them, pictures of it when it can be seen, the risks,
and what an independent reviewer found.

What exists:

- `gypaete ready "<what was done>"` gives one line, kept with the commit in
  `ready.json` (ADR-0028). The question of a merge shows it, with "Changes"
  and "Last words" beside it (ADR-0055).
- [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md),
  accepted on the same day, starts a second Claude Code on a worktree once
  it is ready. Its verdict says what the change does "in two or three
  sentences for someone who does not read code", whether it does what was
  asked, each point with what would go wrong and for whom, blocking or a
  note, the tests added, removed or turned off, and what the change touches.
  Blocking points go back to the author first, three reviews at most, and
  what reaches the owner is what is left open, with the answer of the author
  beside each point. That record does not say how the verdict is shown: it
  leaves it to this one.
- Gypaete knows by git, without anyone's word: whether the commit goes with
  main (`git merge-tree`, ADR-0057), which files it touches, and whether the
  check passed once it ran (ADR-0044).
- The window tests draw scenes on an invented project ("tideline"), and
  `scripts/readme-images` turns some of them into the pictures of the README.
  No picture is ever made from real sessions.
- The side of the terminal shows one thing at a time: the changes, a question
  or a sheet (ADR-0036, 0046, 0049). Comments are sent to an agent at rest
  with `TellAgent` (ADR-0032).

What constrains it:

- An ordinary change has to be read in under a minute.
- ADR-0055 took a compulsory step away on purpose. This view may add none.
- The words of the author are not a proof, nor are those of a second agent.
  The owner has to see which is which without reading code.
- Merging in sets is the usual way (ADR-0044, 0055, 0056).
- A risk has to be said without jargon, and without alarming for nothing.

Three directions were drawn, light and dark, on the same day (references):
A, all of it in the question of a merge; B, a page beside the terminal, in
the place of the code; C, a board of all that is ready in a repository.

## Decision

The owner chose on 2026-12-25 each of the four options that were put to them:
the review beside the terminal, in the place of the code, with one line of it
in the question of a merge (B); pictures drawn by Gypaete, before and after,
by comparing every scene of the repository; a short card from the author with
`gypaete ready`, besides its line; and a review that never opens by itself,
with a dot on "Review" until it was seen.

### Where it is: beside the terminal, in the place of the code (B)

On a worktree that is ready, the button "Changes" above the terminal is
called "Review", with a dot while that review was not on the screen of the
active window. It opens the side as the changes do, beside the terminal of
the author or with all the room, with two faces: **In words**, then **The
code**. The code is ADR-0032 unchanged. A worktree that is not ready has
"Changes" as today: there is nothing to say in words yet.

The page does not open by itself. "Merge" on the line, at the top of the
place and at the bottom of the page does not wait for it, as ADR-0055 says.

### Who says what

Each thing on the page has one of three marks, which do not depend on whether
the news is good:

- **Checked**, a seal: what Gypaete found out itself, from git, from the
  check and from the pictures it drew. Upright.
- **A second agent**, an eye: what the reviewer of ADR-0058 wrote. It did not
  write the change nor see its conversation; it is still an opinion. Upright.
- **Its author says**, quotation marks: what the agent that wrote the change
  claims. In italics, between quotes, always.

Gold is only for what the user should look at before merging, as gold is for
what waits for them everywhere in the window. There is no red: red says that
a check failed or that lines went.

### What it says, in this order

1. **A title**, the line of `gypaete ready`, and under it the number of
   commits and which commit the reviewer read.
2. **Marks** in one row: goes with main; what the change touches, in words;
   how many scenes changed; how many points there are to look at.
3. **What changes for you**: the reviewer's sentences, at most three. Under
   them, in italics, what the author says of it. Without a reviewer, the
   author's sentences alone, in italics, and the marks say "its author only".
4. **Pictures**: one scene before and after, the part that changed outlined;
   the others behind "2 more". Or one line that says why there are none.
5. **To look at**, in gold: each blocking point of the reviewer, in one
   sentence on what would go wrong and for whom, with the answer of its
   author beside it in italics, and every test removed or turned off. Each
   has "Have it fixed" and "It does not matter".
6. **Good to know**: the notes of the reviewer and the risks the author gave,
   three at most, the rest folded. When there is nothing: "Nothing to watch".
7. At the bottom, a field "Ask <worktree> for a change…" and "Merge".

The words of agents are in the language they speak with the user, as for
`gypaete tell` (ADR-0049). The words of the window are in English.

### Where each thing comes from

**The author** gives with `gypaete ready`, besides its line, a short card on
its standard input, in Markdown, under fixed headings, each optional:
`## For you` (what changes for the user, in three sentences at most),
`## How to see it`, `## What could go wrong`, `## Not done`. `gypaete ready
--help` says the format. It is kept with the line in `ready.json`. Claude
Code is told of it at its start, in the words that already tell it of
`gypaete ready`.

**The reviewer** gives its verdict as ADR-0058 says. This view asks nothing
more of it.

**Gypaete** says, from git:

- whether the commit goes with main, as ADR-0057 computes it;
- what the change touches, by the paths of its files, named in words by
  `.gypaete/areas`, an optional file of the repository with one line for each
  prefix: `crates/gypaete-desktop/ the window`. Without it, the top folders
  are named. What it does not touch among the areas is said too: "Not: the
  daemon, the icon";
- that the check will run on the result before main moves, and once it ran,
  how it went (ADR-0044);
- that a commit came after the one the reviewer read.

### The pictures

**Gypaete draws them, never the author.** A repository can have an
executable `.gypaete/pictures`, next to `check`, that is given a directory and
writes in it one PNG for each scene it knows, named by the scene. Here it
would run the scenes of the window tests, as `scripts/readme-images` does.

- **After**: it runs at the commit that is ready, in the worktree, whose build
  is already there, once `gypaete ready` is accepted. One worktree at a time
  on a machine. As for the check, git must find the worktree unchanged after
  it, or the pictures count for nothing.
- **Before**: it runs at the commit of main, in a folder kept for that in the
  data directory, on no branch, built again only for what changed when main
  moved. The pictures are kept by commit of main, so that every worktree
  behind the same main uses the same.
- Gypaete compares the two by their pixels. Only the scenes that differ are
  shown; a scene that is only after is new, one that is only before is gone,
  and both are said. When all are the same, the page says so: "The window
  looks the same in all 24 scenes".
- What it checks is what the code of that commit draws, on invented content.
  The scenes themselves were written by the authors of the repository.

*Amended 2026-12-25: the owner asked that nothing be drawn again when it is
not needed. A repository lists in `.gypaete/pictures-from` the files and
folders its window is drawn from, and pictures are kept by a fingerprint of
what git has there at the commit, not by commit: a worktree whose fingerprint
is that of main is not drawn, and the page says that the window looks as in
main; a main that moved without touching them, or an author who fixed
another file, draws nothing again. Drawing starts as soon as a worktree is
ready, in the background, at the lowest priority so that the agents go
first. The pictures of the last five versions of main are kept.*

A picture taken by the author is refused: it can show the user's real
sessions, and proves nothing.

**There is none**, and the page says why in one line, for: documentation
only; what one scene does not show, such as the daemon, the commands, two
computers or what happens over time; a repository without the script; a
machine without a graphics adapter; and while they are being drawn.

### When something is missing

- **No reviewer**, because the repository has it off (ADR-0058): the marks
  say "its author only", and one line says that what is in italics is its
  word only.
- **Being reviewed**: one line says so and since when. "Merge" is there.
- **Reviewed at an earlier commit**: the page says how many commits came
  since, and that they are being read.
- **The reviewer could not review**, or changed a file: its words are not
  shown, and one line says why.

### A set

The question of a merge together keeps its rows (ADR-0055). Each row has the
first sentence of "what changes for you", with its mark, the number of points
to look at in gold or "Nothing to watch", and the pictures in one line. A
row that is not ticked, because its review runs or a blocking point is left
(ADR-0058), says so on it. Its buttons are "Review", which opens the page of
that worktree and keeps the question, as "Changes" did, and "Last words". The
question of one worktree has the same row. What two changes do together is not
said before the check: it runs on the whole.

### A correction from there

- **Have it fixed** on a point sends that point, with the words the user adds
  if any, to the agent of the worktree, by `TellAgent`, only while it is at
  rest, as comments are sent (ADR-0032). The point then says "Sent", with
  "Take back" until the agent starts.
- **It does not matter** folds the point and keeps that the user said so.
  Nothing is sent.
- The field at the bottom sends what the user writes, the same way.

Once the agent commits, the worktree is no longer ready, as today; it says it
again with `gypaete ready`, and the reviewer reads what changed (ADR-0058).

### The first step

The page with the three marks, from what exists: the line of `gypaete ready`
and its card, the facts of git with `.gypaete/areas`, and the verdict of
ADR-0058 once it exists. Then the pictures, with `.gypaete/pictures` for this
repository. Then the rows of the question.

## Consequences

- The owner reads in words what a change does, sees it when it can be seen,
  and knows each time whose word it is. The page says what was looked at,
  not that the change is right.
- A refactor that the window tests cover can be shown to change nothing on
  the screen, to the pixel, without taking anyone's word.
- **Tokens**: the author writes some hundred words more with each `ready`,
  and every conversation in a worktree reads some fifty more at its start.
  The reviewer costs nothing more than ADR-0058 says.
- **Pictures**: not measured. A build of the window and a run of its scenes
  for each commit that is ready, and for each commit of main that a review
  needs, one at a time on the machine; a graphics adapter; the disk of one
  more folder of main with its builds, gigabytes for this repository. The
  first step measures it before it is turned on here.
- A repository has two more optional files, `.gypaete/areas` and
  `.gypaete/pictures`. Without them the page names folders and has no
  pictures.
- Without ADR-0058, the page still says what git checks and what the author
  claims, marked as such: most of it is then in italics.
- The button "Changes" of a ready worktree changes its name, and its side has
  two faces. The guide, the architecture and the window tests of the changes
  are to be written again.
- The question of a merge grows by a line for each worktree.
- The same page can later be what the Android client shows of a worktree.

## Alternatives considered

- **A: all of it in the question of a merge.** No gesture more: the user reads
  where they agree. A dialog is too small for pictures, a set of five with
  points becomes a long question to scroll, and nothing can be read without
  starting a merge.
- **C: a board of all that is ready in a repository**, a card for each with
  its picture, ticked, and the agreement at its bottom. All of it at a glance,
  the morning after a night of agents. It is a new place away from the
  terminals where corrections are made, it is heavy for one worktree, and it
  remakes the question of ADR-0044 and 0055, which works.
- **The page opens by itself** the first time the user goes to a ready
  worktree, as a sheet does (ADR-0049). Nothing to click. It would shrink a
  terminal the user may be typing in, for something that waits for nothing.
- **Pictures after only, of the scenes the author names.** No folder of main,
  fewer builds. The author would choose what the user sees, and nothing could
  say that the rest is unchanged.
- **Pictures taken by the author.** Nothing for Gypaete to run. They can show
  the real sessions of the user, and prove nothing.
- **No pictures for now.** Nothing to build. The owner judges on pictures.
- **The line of `gypaete ready` only, as today.** Nothing new to ask of the
  author. Without a reviewer, the page would have almost nothing to say.
- **Three levels of risk, with red for the worst.** More nuance. Red says a
  failure in the window, and a point that the reviewer finds is not one yet:
  gold says that it waits for the user.
- **Showing the author's words as facts when the reviewer agrees.** Fewer
  italics. Two agents agreeing is still two opinions, of the same family of
  models.

## References

- Drawings: <https://claude.ai/artifact/ADUfs1NP8Uus5SFMdMBGJE>, light and
  dark, made on 2026-12-25.
- [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md), "An
  agent that did not write a change reviews it before it is merged".
- `scripts/readme-images` and `crates/gypaete-desktop/src/window_tests/`, for
  the scenes the pictures would come from.
