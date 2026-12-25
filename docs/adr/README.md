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
changed in an afternoon does not need one.

## How to add one

1. Copy [template.md](template.md) to `NNNN-short-title.md`, using the next
   free number.
2. Fill it in. Keep it to about one screen. State the alternatives honestly,
   including what they would have done better.
3. Add it to the index below.
4. Submit it in the same pull request as the change it justifies.

## Rules

- An accepted ADR is not rewritten. If the decision changes, write a new ADR
  that supersedes it, and change only the status line of the old one to
  `Superseded by ADR-NNNN`. The history of why the project changed its mind is
  part of the record.
- Statuses: `Proposed`, `Accepted`, `Superseded by ADR-NNNN`, `Deprecated`.
- Facts about other projects are dated and linked, because they go stale.

## Index

| ADR | Title | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](0002-daemon-per-machine-with-thin-clients.md) | One daemon per machine with thin clients | Accepted |
| [0003](0003-pty-first-agent-integration-with-hook-based-status.md) | PTY-first agent integration with hook-based status | Accepted |
| [0004](0004-gpui-for-the-desktop-ui.md) | GPUI for the desktop UI | Accepted |
| [0005](0005-alacritty-terminal-and-portable-pty.md) | `alacritty_terminal` and `portable-pty` for the terminal core | Accepted |
| [0006](0006-session-host-process.md) | A host process per session for agent survival | Superseded by ADR-0016 |
| [0007](0007-iroh-for-remote-transport-and-pairing.md) | iroh for remote transport and QR pairing | Accepted |
| [0008](0008-android-client-on-shared-rust-core.md) | Android client in Kotlin on a shared Rust core | Accepted |
| [0009](0009-git-and-github-through-clis-behind-traits.md) | Git and GitHub through their CLIs, behind traits | Accepted |
| [0010](0010-worktree-model.md) | Worktree model | Accepted |
| [0011](0011-mediated-rooms-for-inter-agent-communication.md) | Mediated rooms for inter-agent communication (off the roadmap since 2026-12-23, see [ideas](../ideas.md)) | Accepted |
| [0012](0012-dual-license-mit-or-apache-2.0.md) | Dual license, MIT or Apache-2.0 | Accepted |
| [0013](0013-sha-256-repository-format.md) | Keep the repository in git's SHA-256 object format | Accepted |
| [0014](0014-protocol-buffers-in-length-prefixed-frames.md) | Protocol Buffers messages in length-prefixed frames | Accepted |
| [0015](0015-clients-pull-grid-updates.md) | Clients pull grid updates, one frame at a time | Accepted |
| [0016](0016-the-session-host-owns-the-terminal-state.md) | The session host owns the terminal state (supersedes 0006) | Accepted |
| [0017](0017-agent-status-from-hooks-given-at-launch.md) | Agent status from hooks given at launch, kept by the session host (refines 0003) | Accepted |
| [0018](0018-git-is-the-record-of-worktrees.md) | Git is the record of worktrees, the daemon keeps a list of repositories (refines 0009 and 0010) | Accepted |
| [0019](0019-the-daemon-is-replaced-on-request.md) | The daemon is replaced on request, and tells which build it is (refines 0002 and 0014) | Accepted |
| [0020](0020-text-is-selected-by-each-client.md) | Text is selected by each client, on the screen it shows (refines 0015 and 0016) | Accepted |
| [0021](0021-each-client-has-its-own-place-in-the-history.md) | Each client has its own place in the history, kept by the session host (refines 0015 and 0016) | Accepted |
| [0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md) | An icon in the notification area, as a client of its own (refines 0002 and 0019) | Accepted |
| [0023](0023-sessions-are-kept-and-started-again-on-request.md) | Sessions are kept on disk, and started again on request (refines 0002, 0016, 0017 and 0022) | Accepted |
| [0024](0024-the-window-shows-worktrees-with-tabs.md) | The window shows working trees, each with tabs, and what is new is a worktree (refines 0010 and 0018) | Accepted |
| [0025](0025-the-daemon-knows-which-agents-are-offered.md) | The daemon knows a list of agents, finds those that are installed, and keeps which are offered (refines 0003 and 0017) | Accepted |
| [0026](0026-each-client-says-the-colors-of-its-terminals.md) | Each client says the colors its terminals are drawn with (refines 0015 and 0016) | Accepted |
| [0027](0027-codex-is-given-its-hooks-and-their-trust-at-launch.md) | Codex is given its hooks, and the trust in them, on its command line (refines 0003 and 0017) | Accepted |
| [0028](0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md) | The agent of a worktree says it is ready to merge, the user merges (refines 0010 and 0018) | Accepted |
| [0029](0029-the-window-merges-a-worktree-that-was-read.md) | The window merges a worktree that is ready, once its agent was read (refines 0017, 0024 and 0028) | Accepted |
| [0030](0030-a-session-is-given-the-environment-of-its-project.md) | A session is given the environment of its project, by direnv (refines 0010 and 0018) | Accepted |
| [0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md) | An agent proposes a session of its own for what is off topic, the user starts it (refines 0010, 0024 and 0028) | Accepted |
| [0032](0032-the-changes-of-a-worktree-are-read-in-its-place.md) | The changes of a worktree are read in the window, before it is merged (refines 0009, 0024 and 0029) | Accepted |
| [0033](0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md) | After a merge, the agents of those it made late are asked to take it in, one at a time (refines 0018, 0028 and 0029) | Accepted |
| [0034](0034-a-selection-reaches-into-the-history-by-line-numbers.md) | A selection reaches into the history, by numbers the session host gives to lines (refines 0015, 0020 and 0021) | Accepted |
| [0035](0035-the-daemon-talks-to-remotes.md) | The daemon pushes, pulls and fetches, and fetches on a timer while a window is open (refines 0009 and 0018) | Accepted |
| [0036](0036-the-changes-are-beside-the-terminal.md) | The changes are shown beside the terminal, or with all the room (refines 0032) | Accepted |
| [0037](0037-the-daemon-keeps-the-order-of-the-repositories.md) | The daemon keeps the order of the repositories, which the window changes by dragging one (refines 0018 and 0024) | Accepted |
| [0038](0038-a-request-goes-to-the-agent-on-its-subject.md) | A request that is off topic goes to the agent that is on its subject, or else is proposed (refines 0031, 0033 and 0039) | Accepted |
| [0039](0039-tasks-in-the-background-keep-an-agent-at-work.md) | Tasks an agent left in the background keep it at work (refines 0017 and 0032) | Accepted |
| [0040](0040-each-window-says-that-it-is-open.md) | Each window says that it is open, and the icon hides it (refines 0022) | Accepted |
| [0041](0041-the-daemon-keeps-the-order-of-the-worktrees.md) | The daemon keeps the order of the worktrees of a repository, which the window changes by dragging one (refines 0018 and 0037) | Accepted |
| [0042](0042-a-proposal-says-what-it-runs-with.md) | A proposal says its agent, model and effort, and the user can change them (refines 0025, 0031 and 0038) | Accepted |
| [0043](0043-what-waits-for-the-user-is-kept-in-one-panel.md) | What waits for the user is asked with a command, and kept in one panel (refines 0033, 0036 and 0038) | Accepted |
| [0044](0044-worktrees-are-merged-together-once-tested-together.md) | Worktrees that go together are merged at once, after one test of the result (refines 0018, 0028, 0029 and 0033) | Accepted |
| [0045](0045-the-icon-sends-the-notifications.md) | The icon sends the notifications, and a window says what is looked at (refines 0017, 0022, 0040 and 0043) | Accepted |
| [0046](0046-a-question-is-shown-beside-the-agent-that-asks-it.md) | A question is shown beside the agent that asks it, and all that waits behind the pill (refines 0043 and 0045) | Accepted |
| [0047](0047-an-agent-is-told-that-its-proposal-was-dismissed.md) | An agent is told that its proposal was dismissed, at once with a reason, at its next turn without (refines 0017, 0031 and 0033) | Accepted |
| [0048](0048-the-limits-of-an-account-come-from-the-status-line-of-its-agent.md) | The limits of an account come from the status line of its agent, and the daemon keeps the last word (refines 0017) | Accepted |
| [0054](0054-a-ready-worktree-stays-ready-when-main-moves-on-without-a-conflict.md) | A ready worktree stays ready when main moves on without a conflict (refines 0028, 0029, 0033 and 0044) | Proposed |
| [0055](0055-a-merge-asks-no-hidden-review-and-says-what-each-agent-said.md) | A merge asks for no hidden review, and says what each agent said (refines 0029, 0032 and 0044) | Proposed |
| [0056](0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md) | One agreement carries a set of worktrees through their conflicts (refines 0033 and 0044) | Proposed |
