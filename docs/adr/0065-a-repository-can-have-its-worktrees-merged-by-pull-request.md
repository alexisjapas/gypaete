# ADR-0065: A repository can have its worktrees merged by pull request

- Status: Accepted
- Date: 2026-12-26
- Refines: [ADR-0009](0009-git-and-github-through-clis-behind-traits.md),
  [ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md),
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md),
  [ADR-0035](0035-the-daemon-talks-to-remotes.md) and
  [ADR-0055](0055-a-merge-asks-no-hidden-review-and-says-what-each-agent-said.md)

**In short.** A setting of the repository, off by default, puts "Open pull
request" in the place of "Merge" on its worktrees. The line of the worktree
then says how the pull request goes. GitHub is asked together with the
remotes, every five minutes while a window is open: no timer is added. A
failure of CI goes back to the agent by itself, three times at most; a comment
goes when the user sends it. The user agrees to each merge, which GitHub makes
with a merge commit.

## Context

[ADR-0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md) keeps
the merge on this machine as the default, and plans a pull request in its
place as a setting of the repository.
[ADR-0009](0009-git-and-github-through-clis-behind-traits.md) has GitHub
reached through the `gh` program. What is left open is how a repository
chooses it, how it shows, when GitHub is asked, what goes back to the agent
without the user, and how GitHub merges.

What was observed on 2026-12-26 with `gh` 2.108.0, by reading only:

- One question about the pull request of a branch took 0.4 seconds.
- `gh event listen` waits for what happens to a pull request instead of
  asking again and again: a review, a comment, a merge, a set of checks that
  completed. Its help says that it is a preview, for accounts that have it
  enabled and for `github.com` only; that it creates a subscription on the
  account, which expires after 24 hours; that the number of them is limited;
  and that what happens while it is disconnected is not told. The list of
  subscriptions of the owner's account was answered, and is empty. The
  command itself was not run, as it would have written to that account.
- `gh` gives the log of the steps of a job that failed: 40 KB for the one
  that was looked at.

A repository can be public, as this one is: anyone can then write a comment
on a pull request. An agent that is given a comment reads it as a request,
and can run commands on the machine of the user.

## Decision

**The repository chooses.** Its menu has "Merge by pull request", off by
default, kept by the daemon next to the one of the review (ADR-0058). It is
only offered where the repository has a remote. Choosing it asks `gh` about the
repository: when it is not on GitHub, or `gh` is missing or not signed in, this
is said, with what to do, and nothing changes. So no menu waits for the network.

**"Open pull request" takes the place of "Merge"** on a worktree that is
ready. Its question shows the title, which is the summary of `gypaete ready`,
and the text, which is the card of its agent; both can be changed. It says
that the branch is sent to GitHub, and who can read it there. One answer
pushes the branch, as ADR-0035 does, and opens the pull request into the
branch that the main working tree has checked out. The review of ADR-0058
runs before, as today.

**The line then follows it**: "#12 · checks running", "#12 · 1 check failed",
"#12 · changes asked", "#12 · can be merged". A click opens it in the place of
the changes: its checks, the log of one that failed, and its comments, each
with "Send to the agent".

**GitHub is asked with the remotes.** The fetch of ADR-0035, every five
minutes while a window is open, also asks for the pull requests of the
repositories that chose them, for the worktrees that are ready or have one
open. So do "Fetch", and what Gypaete does itself: opening one, pushing to it,
merging it. The setting that turns the timer off turns this off too. Without a
window, nothing is asked.

**A check that failed goes back to the agent by itself**, once for each
commit, with the end of its log, when the agent is at rest (ADR-0033). Once
the agent says that it is ready again, its commits are pushed to the pull
request, which the user already agreed to open. This happens three times at
most for a pull request; then it is for the user.

**A comment is only sent by the user**, one by one or all those that are not
resolved. The agent is told who wrote it, and that it is the text of somebody
else. One from someone whom GitHub does not say to have rights on the
repository is marked before it is sent.

**The user agrees to each merge.** "Merge" comes back on the line once GitHub
says that nothing is in the way. It names the commit, and GitHub makes a merge
commit. The main working tree is then brought forward, and the worktree is
removed with its branch, as after a merge on this machine.

"Merge N together" (ADR-0044) leaves these repositories out: GitHub tests
them, not `.gypaete/check`.

## Consequences

- What happens on GitHub is known five minutes late at worst.
- With the window closed, a failure waits: nothing sends it to the agent.
- Commits are pushed without a click, up to three times, on a pull request
  that is open. ADR-0035 pushed on request only.
- Each question starts a `gh`, which goes to the network: one or two for each
  worktree that has a pull request, every five minutes.
- A log can hold what the tests print, and goes to the provider of the agent,
  as what the agent runs itself does.
- A merge commit keeps the commits of the agent: git can tell that the branch
  is merged, and deletes it safely. Repositories that only allow squashing or
  rebasing cannot be merged from Gypaete at first.
- What the main working tree has and GitHub does not goes with the pull
  request: its question says how many commits that is.
- Someone whose rights GitHub keeps private, as those of a member of an
  organization can be, is marked as a stranger.
- A branch that is pushed to a fork cannot be opened from Gypaete at first.
- It works on GitHub only, through what `gh` exposes.

## Alternatives considered

- **Listening with `gh event listen`.** Known within moments, and nothing is
  asked in vain, which is the rule of this project. It is a preview, writes
  subscriptions to the account of the user, keeps one program running for each
  pull request, and still needs a question after each interruption. It can
  come behind the same trait once it is no longer a preview.
- **Asking every minute while checks run.** Known sooner. It is a second
  timer.
- **Asking only when the user looks.** No timer. A failure would wait for
  them, when the point is that it does not.
- **A file in the repository**, such as `.gypaete/pull-request`, instead of a
  setting. Every computer would do the same. It has to be committed, for a
  choice that depends on who works there and on their account.
- **Choosing at each merge**, with both buttons on every line. Nothing to
  set. It asks the same question each time.
- **Sending nothing by itself.** The user decides what the agent works on. It
  takes a visit for each failure, most of which the agent can settle.
- **Sending comments by themselves too.** The loop would close alone. On a
  public repository, anyone could give orders to an agent of the user.
- **Squashing.** One commit for each piece of work on the main branch. Git can
  no longer tell that the branch was merged (ADR-0028), and the commits of the
  agent are lost.

## References

- `gh event listen --help`, `gh pr checks --help` and `gh run view --help`,
  version 2.108.0.
