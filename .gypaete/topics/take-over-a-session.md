# A session started elsewhere is taken over in Gypaete

- Kind: feature
- Stage: idea
- Meant to last: yes
- Theme: Following projects

An agent that works in another terminal is found from Gypaete, and the work
goes on there, with all that was said before.

## What it answers

Asked by the owner on 2026-12-31, for a long conversation started outside of
Gypaete, to go on with from its window.

What is known:

- Claude Code takes a conversation up again with `--resume` and its identifier,
  and Gypaete already does it for the sessions it started
  ([ADR-0023](../../docs/adr/0023-sessions-are-kept-and-started-again-on-request.md)).
- This starts a new program on the same conversation. It does not take the
  program that runs in the other terminal, nor what it left in the background.

## To think about

- Taking up the conversation, or taking the terminal itself: which one is
  simpler, safer and enough. To be looked at in the documentation of Claude
  Code, and tried.
- How the conversations of a project are found and listed, without reading
  what they hold more than needed.
- The first program has to end, or to be at rest, so that two do not write in
  one conversation or in the same files. The window says it before.
- What was at work in the background is lost or not: it is said too.
