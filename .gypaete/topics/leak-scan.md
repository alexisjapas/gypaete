# What should not leave the computer

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Review

A password, a key, an address or a name that got into a commit is seen before
the main branch is pushed to a public repository. It informs, and never forbids.

## Steps

- [x] Look at what a merge or a push adds, with Betterleaks
- [x] Show the kind and the place in the question, with "anyway"
- [x] A merge that goes by itself waits when something is found
- [x] Words of the user, kept in their configuration directory
- [x] Turned off per repository or in general, or replaced by a script
- [ ] Used every day, with few false alarms

## What is left

Pushing the main branch by itself can come once this was used for a while.

## To try

### See a false password before a merge

- Open: A worktree made for this try, in a repository whose scan is on.
- Do: Have a file committed there with a made-up key in it, such as a private key made for the occasion, have the agent say it is ready, and click "Merge". Then cancel.
- Expect: The question names the kind of secret and the file, never the secret itself, and offers to merge anyway.

### Work a week with it

- Do: Merge and push as you always do.
- Expect: It says something only when there is something, and the merges are not slower in a way you notice.
