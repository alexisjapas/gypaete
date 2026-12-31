# Main branches that follow each other between computers

- Kind: feature
- Stage: design
- Meant to last: yes

Work merged on one computer reaches the main branch of the others without going
through a forge.

## Steps

- [x] How it is done, with git over the link (ADR-0053)
- [ ] Think distributed work through again
- [ ] Main branches follow each other
- [ ] Those that parted are joined on request

## What it waits for

A discussion of its own on distributed work, before anything is built: among
others, whether a small computer that is always on is one more peer that keeps
the last known state of the others. See the
[roadmap](../../docs/roadmap.md#4-remote-and-android).
