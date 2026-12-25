# ADR-0064: "Merge" waits for a review at work, unless asked not to

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md)

## Context

ADR-0058 says: "a reviewer at work does not hold 'Merge' back. A merge ends
it", and the question of the merge says that the review is not over. The
owner chose that a review never holds them back.

On 2026-12-25 the owner met it for the first time, on a worktree of another
repository: its agent was done, a reviewer had started by itself, and the
green "Merge" was on the line. Clicking it would have merged and stopped the
reviewer, which nobody had told them of when they looked. The button invites
the owner to cut short a review they did not know was running. The
question that follows says it, but by then the button has already said
"go ahead".

What the window knows today, without asking the daemon more:

- the step of the review of the commit that is ready: running, gone back to
  its author, over, or void (it counts for nothing, and why);
- which session is the reviewer, and whether its program runs, works, waits
  for the user (a permission, the limits of the account) or ended;
- which session is the author, and the same of it.

A review can also stay "running" with nothing behind it: when the daemon is
restarted while a reviewer reads, its reviewer is gone and the review is
still written down as running.

## Decision

In short: **while a reviewer is actually at work on the commit that is
ready, the line and the bar above the tabs do not show the green "Merge",
but a quiet "Being reviewed" that leads to the "Reviewer" tab. "Merge"
comes back when the review is over, with the notification that exists
already. Merging without waiting stays in the menu of the line, with a
question that says the reviewer is stopped and what it found so far is
lost.**

### When "Merge" waits

"Merge" waits only while something makes the review go on:

- **the reviewer reads**: the review is running, and its session works;
- **the points are with the author**: the review went back to its author,
  and the author's program runs (while it works, the line has no button
  already, as for any agent at work).

In every other case "Merge" is there, as today:

- the review is over, with nothing blocking or with points open;
- it is void: the worktree changed under it, it ended without a verdict,
  it was stopped;
- the reviewer waits for the owner (a permission, the limits of the
  account): it does not go on by itself, so nothing is waited for;
- the reviewer's program ended or is gone, the daemon was restarted, or no
  reviewer was started yet;
- the author's program ended while its points were with it.

So a review that fails, stops or hangs never leaves a worktree without its
button. In these cases the question of the merge says what it says today:
that the review is not over, or that it counts for nothing, and why.

### What is drawn

On the line of the worktree, while the reviewer reads:

```
  ● starship-refresh   ready · being reviewed          ( Being reviewed )
```

"Being reviewed" is a quiet mark, not a button that looks like one to
press: no border, the dim color of the text that tells a state. Its
tip says "A second agent reads it. You are told when it is done; the menu
merges without waiting". A click on it opens the "Reviewer" tab.

Once the review is over:

```
  ● starship-refresh   reviewed · nothing blocks       [ Merge ]
```

The bar above the tabs follows the line:

```
  starship-refresh  ready to merge  ( Being reviewed )   | Claude | Reviewer |
  starship-refresh  ready to merge  [ Merge ]            | Claude | Reviewer |
```

### Merging without waiting

The menu of the line of such a worktree has "Merge without waiting for the
review". Its question is that of the merge, with this sentence first:

> A second agent is still reading this change: merging now stops it, and
> what it found so far is lost.

The merge itself is the one of today. The item is in the menu only while
"Merge" waits; otherwise "Merge" is on the line.

### Merge once reviewed

The owner chose on 2026-12-25 to have it now, in this same work. While the
reviewer reads, the menu of the line also has "Merge once reviewed": an
agreement given ahead for the commit that is ready. The mark on the line
then says "Will merge", and the menu "Do not merge once reviewed", which
takes it back.

```
  ● starship-refresh   ready · being reviewed          ( Will merge )
```

When the review is no longer read, the agreement is spent, and the worktree
is merged by itself only if all of this holds:

- the review is over, for that very commit: a new commit spends the
  agreement;
- nothing blocks: a note does not hold it back, it is for the owner;
- the reviewer says the change does all that was asked;
- no test was removed or turned off;
- the check passes. It is merged as one worktree merged together is
  (ADR-0044): apart, with `.gypaete/check`, then main is brought forward to
  what was tested. A repository without the script is refused the
  agreement, with why.

Anything else (points that block, a review that counts for nothing, a check
that fails, a merge of the repository already under way) leaves the
worktree waiting for the owner as any other, with the notification of the
end of the review. A check that fails goes on as it does for worktrees
merged together: an agent is offered to repair it, and the owner is asked.

The daemon keeps the agreement with the review, in `ready.json`, so that it
holds while no window is open and through a restart of the daemon. What the
session of the tests is started with is kept only in memory: after a
restart, that session has the environment of the daemon, as a merge
together that was under way does.

### Merged together

The question that merges several worktrees together leaves a worktree
unticked while "its review is not over" (ADR-0058). It now follows the same
rule as the button: a worktree whose review hangs (its reviewer waits, ended
or is gone) is ticked as any other, and one whose reviewer reads is not. The
two never say different things.

### What is not changed

Every merge still needs the owner's agreement, given at the merge or ahead,
for that commit; a review never forbids one. This is not the merge without
the owner of ADR-0058 (rules C and D), which still waits for the numbers of
the dry run.

## Consequences

- The owner is no longer invited to stop a review they did not know of. The
  ordinary path waits for the notification, which is when there is
  something for them.
- Merging before the review ends takes one gesture more: the menu, then the
  question.
- The button comes and goes with the state of the reviewer: when it waits
  for a permission, "Merge" comes back, and goes again once it works. That
  is what is true, but it moves.
- A review that runs for long keeps "Merge" away for as long: the owner sees
  why, and the menu is there.
- The rule depends on what the window knows of the sessions. A reviewer that
  hangs while it says it works (a network that does not answer) keeps
  "Merge" away until it ends; the menu is there for that too.
- With "Merge once reviewed", a change reaches main that the owner did not
  read the verdict of. What would catch a mistake is the reviewer and the
  check, as in rule D of ADR-0058, but only on worktrees the owner chose one
  by one, after they looked at what the agent said. The owner hears of it
  afterwards, by the merge itself.
- The daemon now begins a merge by itself on a review, which it did only for
  the sets of ADR-0056 before. Such a merge is refused, and the agreement
  spent, when another merge of the repository is under way.

## Alternatives considered

- **Keep ADR-0058 as it is**, "Merge" always there, the question warning.
  No change. The owner found that the button invites a mistake the question
  catches too late.
- **"Merge" there, but grey or with a different word ("Merge now")** while
  the review runs. One gesture less than the menu. It still looks like the
  thing to press, which is what the owner met.
- **Hold "Merge" back while the review's step is "running", whatever the
  reviewer does.** Simpler. A restarted daemon or a reviewer waiting for a
  permission would leave the worktree with no button and nothing that tells
  why.
- **Forbid merging while a reviewer reads.** The owner chose that a review
  never holds them back.
- **"Merge once reviewed" kept by the window.** Nothing to add to the
  daemon. The agreement would be lost when the window closes, without
  anyone told.
- **"Merge once reviewed" as a step of its own, later**, which this record
  recommended at first. The owner chose to have it now.

## References

- [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md), "What
  it can do", "When it runs" and "Merging without the owner".
- [ADR-0044](0044-worktrees-are-merged-together-once-tested-together.md),
  the merge together that an agreement given ahead goes through.
- `crates/gypaete-desktop/src/review.rs` (`at_work`, `holds_back`),
  `crates/gypaete-desktop/src/workspace/ending.rs` (`end_button`),
  `crates/gypaete-daemon/src/reviews.rs` (`goes_once_reviewed`),
  `crates/gypaete-daemon/src/registry/reviews.rs` (`merge_once_reviewed`).
