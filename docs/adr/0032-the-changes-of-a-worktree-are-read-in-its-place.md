# ADR-0032: The changes of a worktree are read in the window, before it is merged

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0009](0009-git-and-github-through-clis-behind-traits.md),
  [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md) and
  [ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md)

**In short.** Every worktree has a tab "Changes" that shows what its branch
changed since it left the branch of the main working tree, then what is not
committed. The daemon asks git for the list of files at once, and for the
lines of one file at a time, when the window comes to them. The view compares
again when an agent there ends its turn or the daemon changed something, and
on request. "Review" on a worktree that is ready opens the changes, then the
message of its agent if it was not read; "Merge" comes after both, and a new
commit asks for the changes to be opened again. Comments are written on lines,
kept by the window, and sent all at once to one agent of the worktree, as a
message in its terminal. The daemon only hands it over while the agent is at
rest, and refuses otherwise: nothing is queued. The window lets go of the
comments once the agent is seen to work.

## Context

Milestone 3 is to review the work of an agent without leaving Gypaete.
[ADR-0029](0029-the-window-merges-a-worktree-that-was-read.md) has "Review"
lead to the last words of the agent, as there was no view of its changes: the
user merges on its word. The owner named this the largest thing missing on
2026-12-24.

What constrains it:

- A branch can change thousands of files, and a file millions of lines. The
  daemon has one thread that owns its state, messages are limited to 16 MiB
  ([ADR-0014](0014-protocol-buffers-in-length-prefixed-frames.md)), and the
  UI thread has the budgets of [performance.md](../performance.md).
- Nothing watches the files of a worktree, and nothing is polled. What is
  known is when the daemon changed something and when an agent ended its turn.
- Untracked files are part of what an agent did, and `git diff` does not show
  them.

## Decision

**The changes are those of the branch.** The base is the common ancestor of
the worktree and of what the main working tree has checked out
(`git merge-base`): what the main branch got since is not shown. What is not
committed, untracked files included, comes after what is committed, under its
own heading. A file that has both is there twice. The main working tree only
has what is not committed.

**The list comes at once, the lines file by file.** `ListChanges` answers
with the files, what became of each and how many lines came and went.
`ReadChange` answers with the lines of one of them, 2000 lines or 256 KiB at
most, and whether there is more. It names the two commits the list was made
from, so that the lines are those of the list even when the branch moved on.
Git runs on threads of its own, as for all that is asked of it, and is ended
as soon as enough was read of what it prints. The daemon keeps nothing.

**What is too much is left out, and said.** 3000 files, 2000 bytes for a
line, 32 MiB for an untracked file whose lines are counted. The window folds
a file of more than 1000 changed lines until it is asked for, and shows
50 000 lines of one at most.

**They are a tab of the place**, before those of its sessions, and take the
place of the terminals. They are open from the tab, from the menu of the line,
or with Ctrl+Shift+D, for any working tree, ready or not. One page has all
the files one after the other, and a list of them beside it where there is
room. The window asks for the lines that are on the screen or about to be,
one request at a time.

**They follow known events.** The window compares again when the daemon says
that worktrees changed or that an agent ended its turn, which it said
already, and when "Refresh" is clicked. What is shown stays until the answer,
and what is read stays where it was on the screen.

**"Review", then "Merge".** On a worktree that is ready, "Review" opens the
changes. A strip above them has the first words of the agent, and a button
that leads to its tab. If its message was not read by then, "Review" leads
there next. "Merge" takes its place once the changes of the commit that is
ready were on the screen of the active window and the message was read. The
window keeps that commit with the rest of how it was left: another one is to
be opened again. When the daemon cannot tell the changes, there is nothing to
open, and that step is passed over.

**Comments are on lines, and belong to the window.** A click on a line, or a
drag over several, opens a box under them. A comment keeps its lines as they
were when it was written, and is shown under them for as long as they are
found: where they were, or else in the only place of the file that has the
same ones. If not, it goes under the name of the file and says that its lines
changed. The window keeps the comments in `window.json` until they are sent.
A worktree that is ready has "Review" and not "Merge" while it has some.

**They are sent as one message, in the terminal of the agent.** `TellAgent`
gives the daemon what the user asks for, in one line, and what goes with it:
for each comment the file, the lines, the code and the words. The adapter of
the agent says how to write that in its terminal. For Claude Code, the
request is typed, the rest is a bracketed paste, and Enter follows, in one
write. Claude Code marks for its model what was pasted, as text its user may
not have written: the typed line is what asks for it to be followed. Control
characters are taken out, so that nothing in a line of code can end the paste
or be read as a key.

**Only to an agent at rest, and never later.** The daemon hands a message to
an agent that is idle or done, by what its hooks said, and refuses one that
works, that waits for an answer, or of which nothing is known. It checks when
it is asked, whatever the window showed. The window says why it cannot send,
and the button comes back when the agent is done.

**The user says which agent.** With one agent there is one button; with
several, one for each, with what it does.

**The comments go once they are taken.** That the bytes were written does not
tell that the agent took them. The window lets go of the comments when that
agent is seen to work, and says until then that it has not started.

## Consequences

- Nothing reaches the main branch without its changes having been opened.
  Gypaete does not know whether they were read, nor how far.
- A merge takes one more click than before. A click on the line of a worktree
  still leads to the agent that has something to say.
- An agent that works changes files while they are read: the lines of what is
  not committed are those of the moment they were asked for, which can be
  later than the list.
- A file edited in a terminal or in an editor shows once an agent ends its
  turn or "Refresh" is clicked.
- The output of `git diff` is parsed by us, in `gypaete-git`: its raw and
  numeric formats for the list, and the patch itself for the lines. The
  settings of the user that would change that output are turned off.
- The window holds the lines it read of one worktree, the last one that was
  opened, and lets go of them when another is.
- What the user had typed in the prompt of the agent, and not sent, goes with
  the message. Gypaete does not know of it, nor that a menu of the agent is
  open: it can then take the message for itself. The comments stay, as the
  agent does not start.
- The way to write to Claude Code was observed, not documented: 2.1.347 took
  34 KB of comments whole and started on them. Another version can change it.
- Codex, OpenCode and Mistral Vibe cannot be sent comments yet: what their
  terminals make of such a message has to be tried first.

## Alternatives considered

- **All of it in one answer.** Simpler, and right for most branches. A
  generated file would exceed the size of a message, and hold back the frames
  of the terminals that share the connection.
- **Git run by the window.** One hop less. A client on another machine could
  not, and git would have two owners.
- **Watching the files of the worktree.** The view would always be right.
  It needs a watch on every directory, and to follow what git ignores, for a
  view that is read when the agent is done. The architecture plans it, and
  this view can use it then.
- **One list for what is committed and what is not.** Shorter. What is not
  committed is not merged: the user has to see which is which.
- **Comparing with the tip of the main branch.** What it got since would show
  as if the worktree took it back.
- **A window or a side panel of its own.** The changes could be seen beside
  the terminal. There is no room for both at the usual size of the window,
  and a tab is what the user knows.
- **Asking to scroll through all of it before "Merge".** It proves no more
  that it was read, and is in the way for a generated file.
- **A library for the comparison** (`gix`, `similar`). No process to start.
  ADR-0009 keeps to the git of the user, which also knows their attributes
  and formats.

- **Keeping the message until the agent is done**, and sending it then.
  Nothing to come back for. The agent may have changed the very lines by
  then, and a message that leaves on its own, while the user looks elsewhere,
  can land on something they were typing.
- **Letting Claude Code queue it**: it takes what is typed while it works.
  It would then act on it in the middle of its turn, which is what the owner
  asked not to do.
- **Pasting all of it.** One rule less. The model is told that a paste may
  not come from its user, and nothing would say that it does.
- **A file with the comments**, and one line that points to it. No limit of
  size and nothing to escape. It leaves a file in the worktree or outside of
  what the agent may read, and the conversation no longer shows what was
  asked.
- **Comments kept by the daemon.** Every client would see them. There is one
  client that has them today; they can move there with the Android client.

## References

- [`git diff`, on its raw and numeric formats](https://git-scm.com/docs/git-diff)
- [`git merge-base`](https://git-scm.com/docs/git-merge-base)
