# Topics started together, and an auto-mode that goes through them

- Kind: feature
- Stage: development
- Meant to last: yes
- Theme: Automation
- Needs: topics, project-page, independent-review
- Branch: auto-mode-batches

Several topics are started at once from the page of a project. In auto-mode,
Gypaete takes the topics that were ticked in batches that should merge without
a conflict, merges what passes the tests and the review, cleans up, and goes on
with the next batch.

## Steps

- [x] The decision accepted (ADR-0070)
- [x] Several topics started at once from the page of a project
- [x] The files each topic would change foreseen, and the batch made from them
- [x] One batch, merged and cleaned up
- [x] The most topics of a batch set by the user, up to nine
- [x] Batch after batch
- [ ] "Start several" ticks first what should merge without a conflict
- [ ] Agents on the other computers too

## What is decided

By the owner, on 2027-01-01: batches by what merges together, nine topics at
most; only the topics that are ticked; merged into main without them when the
tests pass and the review finds nothing that blocks; one computer leads.

The rest is in
[ADR-0070](../../docs/adr/0070-auto-mode-starts-topics-in-batches-and-merges-them.md).
