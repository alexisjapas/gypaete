# ADR-0046: A question is shown beside the agent that asks it, and all that waits behind the pill

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md),
  whose tab "Questions" it takes away, and
  [ADR-0045](0045-the-icon-sends-the-notifications.md), whose "sessions that
  have their questions shown" it says again

**In short.** There is no tab "Questions" any more. The question of an agent
opens on the right of its terminal when the user goes to that agent, and only
there; it goes when the agent has the answer. All that waits for the user, in
every project, is in a list that the gold pill at the top of the window
unfolds, and that pill is only there when something waits.

## Context

[ADR-0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md) gave what
waits for the user a panel on the right side, with a tab "Questions" beside
"Changes" in every place, and opened it by itself in front of the terminal of
the agent that asks. The owner used it on their own desktop on 2026-12-24 and
asked for something else the same day:

- no tab that is always there: with no question open, nothing of it is seen;
- when they go to an agent that has a question open, by the list or by its
  tab, the panel of that question opens beside its terminal, and they only see
  it there: on another agent it is not there;
- a way to see all that waits for them, which is not always there either.
  They spoke of "something above the terminal". It was drawn three ways.

What has to be kept from ADR-0043, which was born of the fear of losing
questions:

- a question outlives its conversation and its worktree: one whose session
  was closed, or whose worktree was removed, has no terminal to open beside;
- the points to follow, and what was answered or put away, are in the panel
  today;
- the terminal keeps the keys when the panel opens, and what was chosen and
  not sent is kept by the window (drafts);
- the panel shares the right side with the changes (ADR-0036), one at a time;
- the icon tells of a question unless the window says that it is shown
  (`shows_questions_of`, ADR-0045).

The gold pill at the top of the list ("1 waiting") and the menu of the icon
already count all that waits; a click on the pill goes from one to the next.

## Decision

**The question is that of the agent on the screen.** When the user goes to
the session of an agent that has a question open, by its line, its tab, the
pill, the menu of the icon or a notification, the panel of that question opens
on the right of its terminal. It also opens when the agent on the screen asks.
The terminal keeps the keys. On another session it is not there, and it is
there again on the way back, with what was chosen and not sent. Of several
questions of one agent, it shows the oldest, with "1 of 2" and a way to the
next.

**It goes once the agent has the answer.** While the answer is held, because
the agent is at work, the panel says "Sent" and offers "Take back"; once it is
written in the terminal and the agent did not start on it, it offers "Give it
again". It goes when the agent takes it, when the question is answered in the
terminal, passed on by hand or put away.

**Closed by hand, it does not answer.** While the question is open and not
shown, a gold button "Question" is in the bar above the terminal, where the
tab was. The panel opens again with that button, with Ctrl+Shift+Q, the next
time the user goes to that agent, or when it asks something new. Never while
the user stays on that agent and types.

**The changes are not pushed away.** When they are open on the side, they
stay, and the question waits behind its gold button, which swaps them. Once
it is answered, the changes come back, as they were.

**Several terminals on the screen**: the panel is to the right of all of them,
and is that of the one that has the keys. A click in another changes it, or
closes it when that one asks nothing. A terminal that asks without having the
keys has a gold edge.

**Where both do not fit** (ADR-0036: less than 360 pixels for the terminals
or 340 for the panel), the panel does not open by itself over the terminal.
The gold button shows it alone, with "Show its terminal" to come back.

**All that waits is behind the pill.** It is there when something waits, and
only then. A click unfolds a list, over the list of worktrees, of all of it in
every project: what each agent asks, the agents that cannot go on, the
documents to accept, the questions whose session or worktree is gone. A line
leads to the agent, which opens its question. Below: the points to follow,
with "Add a point", then what was answered or put away, folded. Ctrl+Shift+Q
unfolds it too when the agent on the screen asks nothing. When only points to
follow are left, the pill stays, without gold: "2 to follow". With nothing at
all, there is no pill.

**A question without its agent opens from that list**, on the right of the
terminal that is shown, or alone when there is none: it says that its session
is closed, and its answer goes to another agent of the project, or is copied,
as in ADR-0043. What is over opens the same way, to be read.

**Ctrl+Shift+Q** shows the question of the agent on the screen, or hides it.
When that agent asks nothing, it unfolds the list of all that waits, or folds
it.

**What a window says is shown** (ADR-0045) is the session that is looked at,
since its question is then on the screen, in the panel or as its gold button;
and every session while the list of all that waits is unfolded in the active
window. Nothing else: not a terminal beside it without the keys, not while a
dialog, a menu or the settings are over it.

## Consequences

- With nothing open, nothing of the questions takes room: the bar has the
  changes and the tabs, and the list has no pill.
- A question is seen where it is answered, next to what the agent did.
- Going from an agent that asks to one that does not gives the terminal
  another size each time, and the program in it draws again. With several
  terminals on the screen, a click from one to another can do so too.
- The pill no longer goes from one waiting agent to the next with each click:
  the list takes one click more, and shows them all.
- The points to follow and what is over are a click further, in the list of
  the pill. Points to follow keep a pill of their own, so that they are not
  out of sight.
- The list is of all projects: "this project" and "all projects" go.
- The rules on what is kept, and on how an answer is given, do not change.
- The window tests of the questions, the guide and the architecture are to be
  written again.

## Alternatives considered

- **A section "Waiting for you" at the top of the list**, above "Terminals".
  All of it is seen without a click. Each agent that asks is then twice in
  the list, and the tree moves down and up under the pointer as questions
  come and go. Drawn on 2026-12-24.
- **A band above the terminals**, as proposals have. It is seen in every
  place. It takes height from the terminal, which draws again each time it
  comes and goes, and it says the same thing in every place. Drawn the same
  day.
- **Keep the tab, shown only when something waits.** Nearest to what there
  is. The owner asked for the question to be seen beside its agent, and not in
  a tab of every place.
- **Open the panel again on its own while the user stays on the agent.** No
  question would be out of sight. It would take room from a terminal the user
  is typing in, after they closed it.
- **Push the changes away when the question opens.** The question would be
  seen at once. The changes were opened on purpose, and the gold button is
  next to them.

## References

- `crates/gypaete-desktop/src/workspace/questions.rs`, `questions/view.rs`
  and `beside.rs`
- The drawings: "Questions on demand", a canvas of the owner, 2026-12-24
