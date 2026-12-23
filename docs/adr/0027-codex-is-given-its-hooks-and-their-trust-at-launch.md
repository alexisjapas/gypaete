# ADR-0027: Codex is given its hooks, and the trust in them, on its command line

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md),
  [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md)

## Context

[ADR-0017](0017-agent-status-from-hooks-given-at-launch.md) decided that an
agent is given its hooks when it is started, and that no file of the user is
written to. It named Codex as the test of whether an adapter is all a second
agent needs. ADR-0003 expected one difficulty: Codex runs a hook only once
the user has trusted it.

What was observed on 2026-12-23 with Codex 0.177.4, in a `CODEX_HOME` of its
own and against a local stand-in for its model, and read in its sources at
the same version:

- `-c hooks.<Event>=[…]` on the command line gives hooks for one run. They
  are a source of their own, next to the files of the user and of the
  project, whose hooks are kept.
- Trust is a digest of what a hook is (its event, command, timeout and
  whether it is asynchronous), kept under the name of the hook in
  `hooks.state`. Codex reads `hooks.state` from the configuration of the
  user and from the command line, and from nowhere else: a project cannot
  trust its own hooks.
- A hook whose digest does not match is not run. Codex says so when it
  starts, and offers to review the hooks, to trust them, or to go on
  without.
- `--dangerously-bypass-hook-trust` runs every enabled hook, those of a
  project included.
- Hooks inherit the environment Codex was started with. That was so too
  while the background server of Codex was running.
- `SessionStart` is sent with the first request, not when Codex starts.
- The `PostToolUse` of calls made together are sent together, once none of
  them waits for the user any more.
- A question to the user is a tool, `request_user_input`: `PreToolUse` when
  it is asked, `PostToolUse` when it is answered.
- A turn that ends because the model does not answer sends no `Stop`, only a
  `PostModelRequest` whose status is `failed`. An HTTP error that Codex
  tried again with success sent none.
- `SessionEnd` is sent for each conversation that was opened, including one
  that `/new` had left behind.
- `codex resume <identifier>` goes on with a conversation, and its hooks are
  told the same identifier.

## Decision

**The daemon starts Codex with its hooks and their digests as `-c` options**,
ahead of what was asked for. Nothing is written, in the directory of the
session or elsewhere.

**Gypaete vouches for its own hooks, and for nothing else.** It computes the
digest of each hook it adds, and gives exactly those. A hook of the user or
of a project is reviewed in Codex as before. The option that bypasses trust
is never used.

**The mapping to the events of ADR-0017 is:** `SessionStart` (except after a
compaction) is started; `UserPromptSubmit` is a turn that starts;
`PreToolUse` is activity, or a wait when the tool is `request_user_input`;
`PermissionRequest` is a wait; `PostToolUse` and `SubagentStop` end the wait
of whoever sent them; `Stop`, `Interrupt` and a failed `PostModelRequest` end
the turn. Events of sub-agents only ever start or end a wait. `SessionEnd`
is not listened to.

**A conversation is taken up again** with the options of the first start that
say how the agent works, then `resume` and its identifier, as ADR-0017 and
[ADR-0023](0023-sessions-are-kept-and-started-again-on-request.md) have it
for Claude Code.

## Consequences

- The seven kinds of events were enough. The daemon, the session host, the
  protocol and the clients did not change: the second agent is one module.
- The user is not asked to review the hooks of Gypaete. That is a question
  Codex means to ask, answered by the program they start Codex with. What is
  answered is narrow: one command of ours, by its exact digest, for one run.
- The way the digest is computed is not documented by Codex. A version that
  changes it makes Codex ask for a review at each start, and shows no status
  until then: it fails where the user sees it, and never by running more
  than it should. A test holds a digest that Codex computed itself.
- Until its first request, a session of Codex shows no status instead of
  *idle*.
- A user who gives `-c hooks.<Event>` or `-c hooks.state` for the same key
  replaces that of Gypaete, and loses the part of the status that came from
  it.
- As with Claude Code, a session shows *waiting* from the request for a
  permission to the end of the tools that were called with it.
- When the model fails and Codex then starts the request again by itself, a
  session could show *done* until the next event. It was not seen.
- Each hook is a process, once before and once after each tool call and once
  per answer of the model.
- It was not tried with an account of OpenAI: the machine it was built on has
  none.
- `sha2` becomes a dependency of `gypaete-agents`. It was in the tree
  already.

## Alternatives considered

- **Leave the review to the user.** It asks Codex's question of the person it
  is meant for. Trust given in Codex is kept for the exact command, whose
  path changes with each build installed by Nix: the question would come back
  at every upgrade, for hooks the user did not write.
- **`--dangerously-bypass-hook-trust`.** One option and no digest to compute.
  It would run the hooks of any project without a review, which is the attack
  that trust is there to stop.
- **Writing `hooks.json` in the home of Codex.** Covers a `codex` typed by
  hand. Rejected for the reasons of ADR-0017.
- **`notify`.** Documented and without trust. It only tells that a turn is
  complete: neither a wait nor a start.
- **Asking `codex app-server` for the digests** before each start. No
  algorithm to follow, but one more process to run and wait for at each start,
  through an interface marked experimental.

## References

- [Codex hooks](https://learn.chatgpt.com/docs/hooks), read on 2026-12-23.
- `codex-rs/hooks/src/engine/discovery.rs` and
  `codex-rs/config/src/fingerprint.rs` in
  [openai/codex](https://github.com/openai/codex) at `rust-v0.177.4`, for how
  a digest is computed.
- `crates/gypaete-agents/src/codex.rs`, whose tests hold the events observed.
