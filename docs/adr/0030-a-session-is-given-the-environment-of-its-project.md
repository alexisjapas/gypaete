# ADR-0030: A session is given the environment of its project

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0010](0010-worktree-model.md),
  [ADR-0018](0018-git-is-the-record-of-worktrees.md)

## Context

ADR-0010 recommends a development shell loaded by direnv as the way to give
each worktree its environment, and nothing in Gypaete made it happen. On
2026-12-23 the owner asked whether an agent that is started on a project has
its environment. It did not:

- A shell loads the `.envrc` of its directory with a hook, when it shows its
  first prompt. An agent is started by the session host directly, without a
  shell: a Claude Code started on this repository had no `cargo`.
- direnv runs a file only once its user allowed it, and keeps that consent
  for a content at a path. Every new worktree has the file at a new path: a
  shell there says that it is blocked.
- The environment of a session is that of the window that asked for it. A
  window opened from the shell of one project gave its environment to the
  sessions of all the others.

## Decision

**What a session runs is given the environment `direnv` makes of its
directory, just before it starts, in the terminal of the session.**

- **The daemon only sees whether there is something to load:** an `.envrc`
  in the directory of the session or above, or an environment that direnv
  loaded elsewhere, and a `direnv` on the `PATH` of the session. Everything
  else is started as before.
- **`gypaete with-environment -- <program>` loads it, then becomes the
  program,** as `after-setup` does. It asks `direnv export json` for what
  changes. What direnv and Nix print is seen as it happens: the first time
  can take minutes.
- **The setup script of a repository is run in that environment** too, and
  the environment is loaded again after it, which can have changed it.
- **A shell loads its own,** with the hook of its user. Nothing is loaded
  for it.
- **The consent given in the main working tree holds in its worktrees, for
  the same content.** When the `.envrc` of a worktree is not allowed, is byte
  for byte that of the main working tree, and that one is allowed, Gypaete
  runs `direnv allow` on it. Shells of the worktree find it allowed too. A
  file that is different, or that was denied, is left to the user.
- **What cannot be loaded keeps nothing from starting.** It is said in the
  terminal, with what to do.
- **Claude Code follows the environment while it runs.** It is given hooks for
  it, beside those that tell its status. It watches the files `direnv` says
  the environment is made of, and runs `gypaete keep-environment` when one of
  them changes. That asks `direnv` what changed since the agent was started,
  and writes it to a script of the session, which each command of the agent
  reads first. The next command is told, on its standard error, once: that the
  environment is being loaded, that it is the new one, or why the one before
  is kept. It is that of the directory the agent was started in, wherever it
  goes. The consent asked is the same: a changed `.envrc` waits for the user,
  who is told too.

## Consequences

- An agent has the tools of its project in every tab and every worktree,
  without `nix develop` in front of each command.
- Only the commands Claude Code runs from then on have the new environment.
  What runs already keeps the one it was started with, as do Claude Code
  itself and the servers it started.
- Any other agent has the environment of when its tab was started, Codex
  included: it is to be stopped and started for the new one. The owner chose
  on 2026-12-24 to build for Claude Code first, and to bring the other agents
  to the same point once Gypaete is more finished.
- One more process runs each time Claude Code starts a conversation or changes
  directory: 9 ms in a project with an environment and 2 ms elsewhere, read on
  2026-12-24 as the mean of 50 runs.
- An agent can change the `flake.nix` that the `.envrc` of its worktree
  loads, which is then run without a question, as soon as it is written.
  direnv does not ask about
  that file in the main working tree either, and an agent already has the
  full access of its user (ADR-0010).
- A program that is not found is said in the terminal, not by the daemon,
  in a project with an environment: it can come from that environment.
- What says that an environment could not be loaded is printed before the
  agent draws over the terminal: it can have to be scrolled back to.

## Alternatives considered

- **Starting agents from an interactive shell,** which would run the hook.
  It depends on the shell and on what its user set up, runs all of their
  configuration, and direnv's hook only runs at a prompt.
- **`direnv exec <directory> <program>`.** One program less. It refuses to
  start anything when the file is not allowed or fails.
- **Telling the agent to run its commands through `nix develop` or `direnv
  exec`** when a file changed. It works for any agent. It relies on the agent
  to do it each time, and costs a start of either for each command.
- **Loading it again before each command.** Nothing to watch. A command would
  wait for a flake to be built, and each would pay for asking.
- **Loading it in the daemon.** What takes minutes would be hidden, and there
  is no terminal to answer in when Nix asks something.
- **Allowing every worktree.** Simpler, and would run a file nobody agreed
  to: that of a branch someone else wrote.
- **Knowing Nix, mise, and the others.** direnv already loads them.

## References

- [direnv](https://direnv.net/), `direnv export` and `direnv allow`.
- [Hooks of Claude Code](https://code.claude.com/docs/en/hooks), `FileChanged`,
  `CwdChanged` and `CLAUDE_ENV_FILE`, read on 2026-12-24 and tried with Claude
  Code 2.1.347 on a copy of this repository: its flake was changed, broken and
  repaired while the agent ran.
- `crates/gypaete-cli/src/environment.rs`, `crates/gypaete-cli/src/reload.rs`,
  `crates/gypaete-daemon/src/environment.rs`.
- `a_program_is_given_the_environment_of_its_project` and
  `the_environment_of_an_agent_that_runs_follows_its_project` in
  `crates/gypaete-cli/tests/cli.rs`.
