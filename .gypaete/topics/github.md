# Pull requests and CI without a browser

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Review

A change goes from an agent to a merged pull request inside Gypaete, and a
failure of CI goes back to the agent that made the change. It is
[milestone 6](../../docs/roadmap.md#6-github-and-ci) of the roadmap.

## Steps

- [x] A repository can have its worktrees merged by pull request
- [x] What failed there goes back to the agent, and its correction is pushed
- [ ] Used with a real pull request on GitHub

## To try

### Merge a real pull request

- Open: A repository that is on GitHub, with `gh` signed in and "Merge by pull request" chosen in its menu.
- Do: Have an agent make a small change. Once it is ready, choose "Open pull request" on its line, send it, then merge it from there.
- Expect: The line follows the checks and the comments, and GitHub shows the pull request as merged.

### Let a failed check go back to its agent

- Open: The same repository, with a check on GitHub that you can make fail.
- Do: Ask an agent for a change that makes the check fail, and open its pull request.
- Expect: The agent is told of the failure by itself, corrects it, and the correction is pushed.
