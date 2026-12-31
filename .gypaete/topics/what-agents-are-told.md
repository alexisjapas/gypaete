# What a project tells its agents, in one place

- Kind: feature
- Stage: idea
- Meant to last: yes
- Theme: Following projects

The page of a project shows all that is particular to it for agents, so that
the user sees at a glance how much there is, and what it says.

## What it answers

Asked by the owner on 2026-12-31. Instructions (`AGENTS.md`, `CLAUDE.md`),
skills, and the rest that agents read are spread over files and folders that
are easy to forget.

## To think about

- What is listed: instructions, skills, commands, agents, hooks, permissions,
  servers of tools, and the files of `.gypaete/`. Which agent reads each one,
  and where it comes from: the project, or the computer of the user.
- For each one, what it is for in a line, its size, when it changed last, and
  the file itself one click away.
- On the page on how a project is set up, a line about conflicts: do the
  instructions and the skills of the project say again, or contradict, what
  Gypaete itself tells an agent when it starts? Two orders that disagree, or
  the same one twice, make the agent work less well.
- What Gypaete tells an agent has to be shown there too, or nobody can compare.
- Finding files needs no agent. Judging a contradiction does: it is asked for
  by the user, and changes nothing by itself.
