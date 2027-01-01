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
