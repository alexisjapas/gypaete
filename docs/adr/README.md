# Architecture decision records

An architecture decision record (ADR) is a short document that captures one
structuring decision: the situation that forced a choice, what was chosen, what
follows from it, and what was rejected. The format comes from Michael Nygard's
[Documenting Architecture Decisions](https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions).

They exist because the reasons behind a design are the first thing a project
forgets. Code shows what was done; an ADR records why, and which alternatives
were already considered, so nobody has to rediscover them or re-argue them
without new information.

## When to write one

Write an ADR when a decision is expensive to reverse or shapes other work: a
dependency that is hard to swap, a process boundary, a protocol or data format,
a data model, a security property, a licensing choice. A decision that can be
changed in an afternoon does not need one. When in doubt, write none.

How the window looks and behaves does not need one: [the guide](../guide.md)
says what it does, and the commit message says why. The owner chooses a whole
new screen or a change of the overall look, on a drawing or in a sentence; the
details are for whoever does the work. The records written before 2027 were less
strict about this, and stay as they are.

## How to add one

1. Copy [template.md](template.md) to `NNNN-short-title.md`, using the next
   free number: `scripts/adr-index | tail -n 1` shows the last one taken.
2. Fill it in. Keep it to about one screen. State the alternatives honestly,
   including what they would have done better. The title, the status and the
   `Refines:` or `Supersedes:` line are all the index has of it: what it
   should say of the record goes there, or in a `Note:` line.
3. Submit it in the same pull request as the change it justifies.

## Rules

- An accepted ADR is not rewritten. If the decision changes, write a new ADR
  that supersedes it, and change only the status line of the old one to
  `Superseded by ADR-NNNN`. The history of why the project changed its mind is
  part of the record. When what is replaced would need no record today, there
  is no new one: the status line of the old one says `Deprecated`, the date,
  and what replaced it in a few words.
- Statuses: `Proposed`, `Accepted`, `Superseded by ADR-NNNN`, `Deprecated`.
- Facts about other projects are dated and linked, because they go stale.

## Index

`scripts/adr-index` lists the records, from the files themselves: number,
status, title, and what each refines or supersedes. Its output is not kept in
the repository: an index that each new record adds a line to, at the same
place, put two branches that each add one in conflict.

```sh
scripts/adr-index                  # all of them
scripts/adr-index | grep Proposed  # those that wait for the owner
```

Two branches that are worked on at the same time may each take the same
number, in files of their own: git merges them without a conflict, and both
keep it. Their file names tell them apart, so a record that cites one of them
links to its file rather than writing only `ADR-NNNN`. `nix flake check` runs
`scripts/adr-index --check`, which fails on a heading that does not match its
file name, on a record without a status and on a link between records that
leads to no file.
