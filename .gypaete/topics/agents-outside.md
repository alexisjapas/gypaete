# Agents that work outside of Gypaete are seen

- Kind: feature
- Stage: idea
- Meant to last: yes
- Theme: Following projects

Work done on a project without going through Gypaete is seen all the same, and
the window says what is missing for it to be followed as well as the rest.
Nothing is imposed: it is told, and the user does it or not.

## What it answers

Asked by the owner on 2026-12-31. An agent started in a terminal of its own had
several others at work, each in a worktree of its own. The window showed the
worktrees, and neither the agents, nor what they did, nor how far they were.

What is known of the reasons:

- Gypaete follows the agents it starts: they are given its hooks at launch
  ([ADR-0017](../../docs/adr/0017-agent-status-from-hooks-given-at-launch.md)).
  One started elsewhere has none, and is not told how to keep a topic up to
  date either.
- A session is tied to the folder it was started in. The agents that one agent
  starts are counted with it, and not shown in the worktrees where they work:
  this would be missing in Gypaete too.
- A topic is tied to a worktree by the name of its branch, or by the `Branch:`
  line of its file. Its stage and its steps move when somebody writes them.

What is there since 2027-01-01, for the worktrees such an agent leaves: whether
one is finished or was left unfinished, and the programs that have their folder
there, read when the worktrees are listed. It tells that somebody is there, not
which agent nor what it does. An agent that works there from another folder is
only seen by what it runs and what it changes.

## To think about

- For a worktree where something works unseen, a line that says what is
  missing: started by Gypaete, tied to a topic, steps kept up to date. It may
  belong with the page on how a project is set up.
- How an agent started elsewhere can declare itself, once, by itself or by a
  click, without a file added to the project.
- Which agent works in which worktree, when one agent has several at work.
