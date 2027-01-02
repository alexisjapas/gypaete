# Main branches that follow each other between computers

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Computers
- Needs: other-computers, distributed-work

Work merged on one computer reaches the main branch of the others without going
through a forge.

## Steps

- [x] How it is done, with git over the link (ADR-0053)
- [x] Main branches follow each other
- [x] Those that parted are joined on request
- [ ] Used between two real computers

## What it waits for

A discussion on [distributed work](distributed-work.md), before anything more is
built. See the [roadmap](../../docs/roadmap.md#4-remote-and-android).

## To try

### Have a merge reach the other computer

- Open: The window on both computers, connected, with this project on each and nothing uncommitted in their main working trees.
- Do: Merge a worktree on one of them, then look at the main branch on the other.
- Expect: The other has the commit a moment later, without a push.

### Join two main branches that parted

- Open: The same two computers, disconnected from each other on the page "Computers".
- Do: Merge something different on each, connect them again, and click "Join" on the line of the main branch, which says "parted".
- Expect: The tests run first, then both main branches have both changes.
