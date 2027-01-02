# Roadmap

Milestones are ordered so that each one ends with something usable every day,
and so that the riskiest technical assumptions are tested first. A milestone is
finished when its exit criterion is met, not when its list is ticked.

**Current status: milestones 0, 1 and 2 done; milestone 3 in progress.** Of
milestone 3, the first step of the review by an agent that did not write the
change exists, tried once with the real Claude Code, and so does the first
step of the review in words, tried in tests; their other steps are left. Of
milestone 4, the link between two computers, the other computer in the window,
pairing from the window and main branches that follow each other exist, tried on
one computer; not yet between two.

| # | Milestone | Exit criterion |
|---|---|---|
| 0 | Foundations | Latency and memory measured, budgets set |
| 1 | Daemon and sessions | You close the UI and the agents keep running |
| 2 | Worktrees and status | Gypaete replaces your current setup |
| 3 | Review | You review without leaving the tool |
| 4 | Remote and Android | You unblock an agent from your phone |
| 6 | GitHub and CI | The loop closes without a browser |
| 7 | Afterwards | Not a single milestone; see below |

There is no milestone 5. It was the rooms in which agents talk to each other,
which the owner took off the roadmap on 2026-12-23 to keep to the base of the
tool first; it is now among the [ideas for later](ideas.md). The other
milestones kept their numbers, so that what refers to them still does.

## Next, in this order

The owner decided it on 2026-12-31: Gypaete becomes the place where they run
all their projects, and what follows a project comes before the phone.

1. **The page of a project**: where it stands, at a glance
   ([ADR-0065](adr/0065-a-project-opens-on-a-page-of-its-own.md)). It **exists**
   since 2026-12-31, tried in tests; the owner has yet to use it.
2. **Topics with their stages**: what a project works on for a while, one small
   file each in its repository, kept up to date by the agents
   ([ADR-0066](adr/0066-each-topic-of-a-project-is-a-small-file-of-its-repository.md)).
   They **exist** since 2026-12-31, with their graph and their board on the
   page of the project and what each agent is doing
   ([ADR-0067](adr/0067-an-agent-tells-what-it-is-doing-in-words-that-hold-nothing-of-it.md)).
   Tried in tests, and with the topics of this repository; the owner
   has yet to use them. An auto-mode goes through them in batches
   ([ADR-0070](adr/0070-auto-mode-starts-topics-in-batches-and-merges-them.md)):
   it **exists** on one computer since 2027-01-01, tried once with real agents
   on a throwaway repository. Agents on the other computers are planned.
3. **A home for all projects**: every project, its open topics and what waits
   there. It **exists** since 2026-12-31, tried in tests; the owner has yet to
   use it.
4. **The phone** (milestone 4). Still wanted, as a native client that is fast
   and fluid, to follow the work and drive it when away. The computer stays the
   main cockpit.

**To be discussed first: distributed work.** Main branches that follow each
other ([ADR-0053](adr/0053-each-computer-merges-into-its-own-main-branch.md),
step 2 of the two computers in milestone 4) are kept, and wait for a discussion
of their own on how work is spread over several computers. One thing it has to
look at is a small computer that is always on, a Raspberry Pi with 8 GB: a peer
like the others, that keeps the last state known while the others are off and
can run small checks. Nothing of it is designed.

## 0. Foundations

**Status: done. The exit criterion was met on 2026-12-22, and the first CI run
passed the same day.**

The goal is to remove the largest technical risk before building on it: does a
GPUI application with an embedded terminal behave well on NixOS?

- Cargo workspace, Nix flake with a development shell, CI.
- License files, contribution guide, architecture decision records.
- Prototype: one GPUI window on NixOS running Claude Code in a terminal
  (`gypaete-term` for PTY and emulation, `gypaete-desktop` for the window).

**Exit criterion:** input latency and memory are measured on the prototype, and
budgets are written down for later milestones to defend. No budget is fixed
before it has been measured.

What came out of it:

- The answer to the question is yes, on the one configuration tried: NixOS
  under Wayland with a Vulkan adapter. The flake provides what GPUI needs, as
  a development shell and as a package.
- The measurements and the budgets are in [performance.md](performance.md).
- A first working session of Claude Code ran in the prototype the same day.
  It showed one defect: the wheel moved through the input history instead of
  scrolling, because the terminal did not report mouse events to programs
  that ask for them. Mouse reporting was added, with tests that reproduce the
  case. Nothing else was reported in that session.
- An unplanned finding: this repository uses git's SHA-256 object format, and
  released versions of Nix cannot read such a repository. The repository keeps
  that format ([ADR-0013](adr/0013-sha-256-repository-format.md)); the
  workaround and its costs are in
  [CONTRIBUTING.md](../CONTRIBUTING.md#why-path).

## 1. Daemon and sessions

**Status: done. Implemented on 2026-12-23, with the three decisions it rests on
accepted the same day, and in use every day since: see milestone 2.**

Introduces the process architecture everything else depends on. See
[ADR-0002](adr/0002-daemon-per-machine-with-thin-clients.md) and
[ADR-0006](adr/0006-session-host-process.md).

- The daemon (`gypaete daemon`) and the versioned client protocol over a
  local socket.
- Session host processes that keep agents alive across daemon restarts.
- Attach and detach from the desktop client; several sessions at once.
- The CLI (`gypaete`): list, create, attach, close.
- Open decisions to settle here, each with an ADR: the wire format, and whether
  clients receive raw terminal output or grid updates.

**Exit criterion:** you close the UI, and restart the daemon, and the agents
keep running; reattaching shows the exact screen.

What came out of it:

- The exit criterion is checked by tests rather than by hand. One closes the
  window and opens another on the same session. Another kills the daemon
  outright and compares the screen and the input modes a client gets from the
  next daemon with what it had before. See
  [architecture.md](architecture.md#testing-strategy).
- The two open decisions are settled by
  [ADR-0014](adr/0014-protocol-buffers-in-length-prefixed-frames.md)
  (Protocol Buffers) and [ADR-0015](adr/0015-clients-pull-grid-updates.md)
  (grid updates, which the client asks for). The owner accepted the second
  one on a condition: the clients of a session shared one scroll position
  then, and each had to be able to get its own later. Each got it during
  milestone 2.
- An unplanned decision: the exact screen cannot be rebuilt from a bounded
  buffer of recent output, as ADR-0006 planned, so the host keeps the terminal
  state itself.
  [ADR-0016](adr/0016-the-session-host-owns-the-terminal-state.md) records
  that and supersedes ADR-0006.
- The daemon is not a program of its own: `gypaete daemon` and `gypaete host`
  are commands of the one `gypaete` program. Clients start the daemon when
  none runs.
- Typing through the daemon costs about 0.6 ms more than in the prototype and
  stays within the budgets; see [performance.md](performance.md).
- What it leaves out is listed in
  [architecture.md](architecture.md#known-gaps).

## 2. Worktrees and status

**Status: done. The owner said on 2026-12-25 that Gypaete is the tool they use
every day, which is the exit criterion. The status of Claude Code sessions,
repositories and worktrees exist since 2026-12-23, from the command line and
from the window, and Codex reports its status since the same day.**

Makes Gypaete usable as the daily driver. See
[ADR-0003](adr/0003-pty-first-agent-integration-with-hook-based-status.md) and
[ADR-0010](adr/0010-worktree-model.md).

- Repository registry. **Exists**, as `gypaete repo` and as "Add a
  repository" in the window.
- Worktree creation and removal, with a per-repository setup script.
  **Exists**, as `gypaete new --worktree` and `gypaete worktree`, and in the
  window, which lists every worktree with or without a session.
- Launching an agent in a worktree. **Exists**, from the command line and
  from the window (Ctrl+Shift+N, and the `+` of a repository).
- Claude Code hooks reporting status: working, waiting, done. **Exists.**
- Dashboard of all sessions and their status; desktop notifications when an
  agent starts waiting or finishes. **Exists** as `gypaete list`, arranged
  by worktree, and as the list of the window, where each working tree says
  the most pressing of what its tabs say.
- The window arranged by working tree, as Orca is: under each repository
  its main working tree and its worktrees, drawn as a tree; in each, tabs
  that are agents or terminals, dragged beside or above one another; a
  worktree made from the line of its repository, under a name that is
  proposed, whose branch can be renamed afterwards; the agents that are installed found, and those that
  are offered chosen in the window. Not in the first plan of this
  milestone: the owner asked for it on 2026-12-23. **Exists** since that
  day ([ADR-0024](adr/0024-the-window-shows-worktrees-with-tabs.md) and
  [ADR-0025](adr/0025-the-daemon-knows-which-agents-are-offered.md)).
  It was tried in the tests of the window,
  with programs that stand for the agents, and not yet by hand. OpenCode and
  Mistral Vibe are started as plain programs: their status is not shown.
- An icon in the notification area of the desktop, to see that Gypaete runs
  and whether an agent waits, to be notified while the window is closed, and
  to restart or stop it. Not in the first
  plan of this milestone: the owner asked for it on 2026-12-23. **Exists**,
  as `gypaete-tray`, which the window starts.
- Sessions that come back when Gypaete is opened again after everything was
  stopped, or after the machine was restarted: the list of the sessions,
  what their terminals showed, and each agent started again with its own
  resume, where it has one. Not in the first plan of this milestone: the
  owner asked for it on 2026-12-23. **Exists** since that day: a session
  that has no host is listed as stopped, and is started again when it is
  asked for.
- Then Codex as the second agent. Adding it is what validates the agent adapter
  abstraction; one agent proves nothing about it. **Exists** since
  2026-12-23, tried with the real Codex 0.177.4 against a local stand-in for
  its model, and not with an account.

**Exit criterion:** you use Gypaete instead of your current setup for real
work.

What came out of it:

- How the status is obtained is recorded in
  [ADR-0017](adr/0017-agent-status-from-hooks-given-at-launch.md).
  Claude Code is given its hooks on its
  command line, so no file of the user is modified, and the session host
  keeps the status, so it survives the daemon.
- A fifth state, *idle*, was added to the four of ADR-0003: an agent that
  was asked nothing yet is neither working nor done.
- It was tried with the real Claude Code 2.1.347 in one short session with
  one permission and one question, and each state showed when expected,
  before it was used every day.
- One hook costs 1.6 ms; see [performance.md](performance.md).
- An agent that ends its turn with tasks in the background was shown as done.
  It stays at work until they end, for Claude Code only
  ([ADR-0039](adr/0039-tasks-in-the-background-keep-an-agent-at-work.md)).
- How repositories and worktrees are kept is recorded in
  [ADR-0018](adr/0018-git-is-the-record-of-worktrees.md).
  Git is the record of the worktrees, the daemon only
  stores a list of repositories, and that list is a JSON file: SQLite was
  planned for it and is put off until something needs it.
- Worktrees hold work that is not committed, so they go in a data directory
  that survives a logout, `~/.local/share/gypaete` by default, and not in the
  runtime directory.
- The setup script runs in the terminal of the session that asked for the
  worktree, before its program, so what it does is seen and a failure stays
  on the screen.
- It was tried by hand on a throwaway repository: a task with its branch,
  its worktree and its setup, a second terminal joining it, the refusals to
  remove it. The real Claude Code 2.1.347 was started once in a new worktree
  of a repository whose folder it already trusted: it did not ask to trust
  the worktree, and reported its status. No real task was done that way.
- Using it showed that a program that was just built finds the daemon of
  the build before, and that nothing said so. The daemon now tells which
  build it is and is replaced on request, without ending a session:
  [ADR-0019](adr/0019-the-daemon-is-replaced-on-request.md).
  The daemon that replaces another takes the
  place itself, so that a window of the build before cannot bring the old
  one back; a window whose build was replaced says so, and the list says
  which sessions run in a host of another build than the daemon.
- The same day also closed gaps that using it meets first. Text is selected
  with the mouse in the terminal and copied
  ([ADR-0020](adr/0020-text-is-selected-by-each-client.md)), into the history
  as well since 2026-12-24
  ([ADR-0034](adr/0034-a-selection-reaches-into-the-history-by-line-numbers.md)).
  A program is told when its terminal gains
  and loses the focus. The prompt for a task is edited where its cursor is,
  pasted into, and takes an argument in quotes. A repository whose directory
  has a name no repository can have, such as `.nixos-config`, could not be
  added from the window: it now gets a name made from that of its
  directory.
- Each client attached to a session has its own place in its history, which
  the owner had required when accepting
  [ADR-0015](adr/0015-clients-pull-grid-updates.md): one that scrolls back
  no longer moves the others, and what one types brings only its own view
  back. It is the session host that keeps the places
  ([ADR-0021](adr/0021-each-client-has-its-own-place-in-the-history.md)).
  It is covered by tests with two
  clients; it was not tried with two windows by hand.
- A repository is forgotten from the window, which only the command line
  did.
- The owner used the window by hand on 2026-12-23, and asked for what it got
  in the way of: a worktree is removed with its tabs, after a box is ticked
  when something runs there, and the question says whether its work is
  merged; `exit` closes the tab of a terminal, and leaving Claude Code or
  Codex closes theirs; a
  repository whose folder was moved is found again instead of offering a
  terminal that cannot start; a new worktree asks for its name; tabs are
  dragged to share the screen, and given more or less room; a click on the
  eye makes the list narrow; and the mark of an agent at work turns. All of
  it was tried in tests only.
- The owner then asked for the list to be given any width by its edge, and
  the one its words need by a double click; for the names of the
  repositories to be written upwards when it is folded, instead of cut to
  two letters; and for the tab that is shown to be dragged beside another
  one. This was tried in tests only too.
- The owner chose, among drawings, another eye, whose two lids are the
  crescents around its globe; the name of the window in capitals, with an A
  that has no bar; and the lids that go round the eye as the mark of an
  agent at work, in the place of a ring.
- The window had an `×` on each line of its list, to close a session, remove
  a worktree or forget a repository. The owner found them dangerous: they
  are now in the menu of a right click, and closing a session whose program
  still runs is asked first, with Ctrl+Shift+W too. Sessions and tasks are
  started from the line of the place they are for, no longer from the bottom
  of the list, where only adding a repository is left.
- Once its windows were closed, nothing on the desktop showed that Gypaete
  ran, and an upgrade left the daemon and the windows to be replaced one by
  one. An icon in the notification area now shows whether the daemon runs
  and whether an agent waits; its menu opens the window on a session that
  waits, restarts Gypaete as the build that is installed, and stops
  everything
  ([ADR-0022](adr/0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)).
  A window whose build was replaced
  opens the next one by itself when it can. It is covered by tests on a
  session bus of their own, and was tried by hand the same way with the
  real daemon. The owner saw it in the panel of COSMIC the same day: the
  eye looked smaller than the icons next to it, and a click opened one more
  window each time. The eye was drawn larger and a click opens the menu
  since then, which was not seen in a panel yet.
- Stopping everything, logging out or restarting the machine left nothing:
  the list of the sessions was the list of the hosts that ran. The daemon
  now keeps what it takes to start each session again, and a session
  without a host is listed as stopped
  ([ADR-0023](adr/0023-sessions-are-kept-and-started-again-on-request.md)).
  The owner chose that nothing
  starts by itself: a click on a stopped session starts it, and so does
  `gypaete attach`. An agent goes on with its conversation, a shell is a
  new shell in the same directory, and any other program waits for Enter in
  its terminal, so that a click runs no build a second time. A host that
  ends on request writes what its terminal holds, and the next host of the
  session starts from it: the terminal shows what it showed. "Stop
  everything" in the icon now stops the sessions and no longer forgets
  them; closing a session is what forgets it.
- It is covered by tests at each level, the window included, and was tried
  by hand with a real shell and a real program: the daemon and the hosts
  told to terminate, the runtime directory taken away as a restart of the
  machine empties it, and the sessions listed and started again. A real
  restart of the machine was not tried, nor a conversation of the real
  Claude Code taken up again.
- Building it showed two faults that were there before. What an agent
  reported while its session was being started was refused as a report of
  no session, so that an agent that started fast stayed without a status:
  such a report now waits for the session. And a daemon that stopped could
  end before it had written what it had to say to its clients: it now
  waits for that, one second at most.
- Codex needed an adapter and nothing else: the events, the host, the
  protocol and the clients are those made for Claude Code. What was
  particular to it is that it only runs hooks that were trusted: Gypaete
  vouches for its own when it starts Codex, and for no other
  ([ADR-0027](adr/0027-codex-is-given-its-hooks-and-their-trust-at-launch.md),
  which the owner accepted the same day).
- What these leave out is listed in
  [architecture.md](architecture.md#known-gaps).

## 3. Review

- Merging the work of a worktree, which the owner asked for on 2026-12-23
  ([ADR-0028](adr/0028-the-agent-of-a-worktree-says-it-is-ready-to-merge.md)).
  In this order:
  - `gypaete ready`, with which the agent of a worktree says that it can be
    merged, once Gypaete has checked it against git; shown in the window and
    in the list. **Exists** since that day. It was tried by hand on a
    throwaway repository, in tests, and once by Claude Code.
  - The merge itself, on this machine, from the line of a worktree that is
    ready, with its removal, once what its agent said last was read
    ([ADR-0029](adr/0029-the-window-merges-a-worktree-that-was-read.md)).
    **Exists** since that day. The
    owner merged a first worktree with it the same day.
  - Several that are ready, merged one at a time: after each merge the agent
    of the next one is asked to take it in and to run the tests again
    ([ADR-0033](adr/0033-the-agents-of-late-worktrees-are-asked-one-at-a-time.md)).
    **Exists** since 2026-12-24, for Claude Code.
  - Several that go together, merged at once after one test of the result
    ([ADR-0044](adr/0044-worktrees-are-merged-together-once-tested-together.md)).
    **Exists** since 2026-12-24. The agent that repairs is Claude Code.
  - Those of such a set that conflict, merged next by themselves once their
    agents resolved it
    ([ADR-0056](adr/0056-one-agreement-carries-a-set-of-worktrees-through-their-conflicts.md)).
    **Exists** since 2026-12-25, for Claude Code. This and the merge of a set
    were tried that day on a throwaway repository, not in daily work.
- A review by an agent that did not write the change, before it is merged
  ([ADR-0058](adr/0058-an-agent-that-did-not-write-a-change-reviews-it.md)),
  accepted on 2026-12-25. Its first step **exists** since that day, for
  Claude Code as author, tried in tests and once with the real one on a
  throwaway repository; it is to be tried on the next ten worktrees that are
  ready here. The review of how conflicts were resolved and that of what an
  agent repairs in a merge together **exist** since 2026-12-26, tried in tests
  only. The dry run of merges without the owner **exists** since that day too,
  tried in tests only: its list is to be looked at after two weeks of use, which
  is **planned**, as are the model in the settings, other authors and the
  "Review" page.
- The review in words, for someone who does not read code
  ([ADR-0059](adr/0059-a-review-in-words-tells-what-was-checked-from-what-is-claimed.md)).
  Accepted on 2026-12-25. Its first step **exists** since that day, tried in
  tests: the page in words with its three marks, the card of `gypaete ready`,
  `.gypaete/areas`, the rows of the question of a merge, and the pictures of
  the window, before and after, drawn by Gypaete as soon as a worktree is
  ready, tried in tests and once on a copy of this repository.
- The changes of a worktree, file by file, against the branch of the main
  working tree, opened before it is merged
  ([ADR-0032](adr/0032-the-changes-of-a-worktree-are-read-in-its-place.md)).
  **Exists** since 2026-12-24, tried in tests
  and not in daily work.
- Comments on specific lines, sent back to the agent as feedback, all at once
  and only while it is at rest (the same decision). **Exists** since
  2026-12-24, for Claude Code only. The real one took such a message whole in
  a throwaway repository; it was not used in daily work.
- What waits for the user, in one panel by project: what agents ask with
  `gypaete ask`, the documents to accept and the points to follow, all kept on
  disk, with the answers given to the agent as messages
  ([ADR-0043](adr/0043-what-waits-for-the-user-is-kept-in-one-panel.md)).
  The owner asked for it on 2026-12-24. **Exists** since that day, for Claude
  Code.
- What agents explain, on a sheet beside their terminal, written with
  `gypaete tell`
  ([ADR-0049](adr/0049-an-explanation-is-told-on-a-sheet-beside-the-terminal.md)).
  The owner asked for it on 2026-12-25. **Exists** since that day, for Claude
  Code, tried in tests only.
- Push from the tool, with where each branch stands against its remote, and the
  remotes fetched every five minutes while a window is open
  ([ADR-0035](adr/0035-the-daemon-talks-to-remotes.md)). **Exists**
  since 2026-12-24, tried in tests only.
- Commit from the tool: what is not committed in a working tree, the main one
  included, all of it in one commit, with a message the user writes under its
  heading in the changes, refused while an agent there is at work
  ([ADR-0060](adr/0060-what-is-not-committed-is-committed-from-the-changes.md)).
  The owner accepted it on 2026-12-25. **Exists** since that day, tried in
  tests only.

**Exit criterion:** you review an agent's work and send it corrections without
leaving the tool.

## 4. Remote and Android

See [ADR-0007](adr/0007-iroh-for-remote-transport-and-pairing.md) and
[ADR-0008](adr/0008-android-client-on-shared-rust-core.md).

Two computers come first, before the phone: the owner decided it on 2026-12-24.
Both need the same connection, and heavy work is then run on the computer that
is made for it. The link between them, their pairing in a terminal,
`gypaete --computer` and the other computer in the window exist since
2026-12-25; the rest is planned.

- One window on the daemons of several computers. A repository that is on two
  of them is shown once, and its worktrees say which computer they are on.
  Those of a computer that does not answer are grayed, in the last state known.
- A task starts on the computer of the window, unless another is chosen from a
  small arrow beside the button.
- iroh transport for the client protocol.
- Pairing by QR code; listing and revoking paired devices.

For the two computers, the steps decided on 2026-12-25 with
[ADR-0050](adr/0050-other-computers-are-reached-through-a-link-program-over-iroh.md)
to [ADR-0053](adr/0053-each-computer-merges-into-its-own-main-branch.md),
all accepted that day. Each one is used before the next is started. Nothing is
delivered before the window shows the other computer: the owner chose not to
have the command line alone first.

1. **The other computer in the window of each.** The program `gypaete-link`
   on both; the pairing with a code on both screens, in a terminal, and
   forgetting a computer; `gypaete --computer <name>` for every command. One
   connection per computer in the window; a repository shown once, a worktree
   of the other computer labelled with its name and listed below those of
   this one, those of a computer that does not answer grayed; the arrow beside
   the "+" that starts a task; what waits on every computer in the panel; an
   indicator that says whether this computer is open and to how many it is
   connected. A worktree is merged on its own computer, and the main branches
   meet through the remote, as today.
   Built: the link, the pairing in a terminal, forgetting, `--computer`, and
   the window part, tried in tests with a second daemon and a stand-in for the
   link, not yet between two real computers. Closing the tab of a session of
   another computer ends it there, after a question that names the computer,
   as for this one: the owner chose it on 2026-12-25.
2. **Main branches that follow each other by git over the link**, and are
   joined on request, by "Join", when both moved while apart.
   Built, and tried with two links and two daemons on one computer, not yet
   between two real computers. What comes after it waits for the
   [discussion on distributed work](#next-in-this-order).
3. **The icon of every computer, and pairing from the window.**
   Built: the page "Computers", opened by the indicator, where this computer
   is open, closed or offline, a computer is disconnected and connected
   again or forgotten after a question
   ([ADR-0062](adr/0062-the-computers-are-kept-on-a-page-of-the-window.md)), and
   where the computers of the local network that show the same page are listed
   and paired with a click
   ([ADR-0067](adr/0067-two-computers-see-each-other-while-their-page-computers-is-shown.md)).
   Built too: the icon counts and tells for every computer, tried in tests
   and between two links on one computer, not yet between two real ones.
4. **Another network**: the choice of a relay.
   Built: the public relays of iroh or one of the user's own, off until the
   user says yes
   ([ADR-0068](adr/0068-computers-reach-each-other-from-anywhere-through-relays-of-a-list.md),
   [ADR-0069](adr/0069-one-relay-at-a-time-and-what-a-refused-stranger-can-see.md)).
   Not used yet between two real homes, nor on a mobile network.
5. **Dictation on the computer one is at**, into whatever has the keys, on
   either computer
   ([ADR-0069](adr/0069-gypaete-writes-what-is-said-to-the-window.md)).
   Built: `gypaete voice`, which lists models, downloads them, and compares on
   the voice of the user what they write; and in the window the key, the sign
   that it records, and the models in the settings. Left: the owner says which
   models are good enough, and what makes them better at words of code: see
   [the topic](../.gypaete/topics/voice.md).

- Android supervision client: session status, the agent's terminal, sending a
  prompt, answering a permission request.
  Built: the application, paired by a QR code
  ([ADR-0070](adr/0070-a-phone-runs-the-link-in-its-application-and-is-paired-by-a-code-it-reads.md)),
  which opens on what waits, shows the conversations and the terminals of the
  agents, answers what they ask, and merges what was reviewed. Nix builds it from
  pinned sources. Tried on an emulator, not yet on a real phone. Left: a use of
  it away from home.
- The daemon running on a VPS.

**Exit criterion:** you unblock a waiting agent from your phone, away from your
network.

## 6. GitHub and CI

See [ADR-0009](adr/0009-git-and-github-through-clis-behind-traits.md).

- Pull request creation and status, also as the way a repository has its
  worktrees merged, in the place of a merge on this machine.
- CI status and logs.
- Sending a CI failure or a review comment back to the agent that owns the
  worktree.

Begun on 2026-12-26, ahead of its turn, at the request of the owner. The three
points above are built, in the daemon and in the window, as
[ADR-0065](adr/0065-a-repository-can-have-its-worktrees-merged-by-pull-request.md)
has them. They were tried with a stand-in for GitHub only: what is left is the
exit criterion, with a real pull request.

**Exit criterion:** a change goes from agent to merged pull request without
opening a browser.

## 7. Afterwards

Not ordered among themselves yet, except that macOS comes early and native
Windows comes last. The code is kept free of Linux-only assumptions outside
platform modules from the start so that these ports stay cheap.

- macOS.
- Push notifications on Android. They go through Google's push service, so they
  need a small relay; how to reconcile that with "no account" is to be designed
  then.
- Native Windows.
- A structured mode through a protocol such as ACP, in addition to the
  pseudo-terminal mode: a unified conversation view, which is also what makes a
  phone screen comfortable.
  The owner asked for it on 2027-01-01, before the rest of this list, and
  accepted how:
  [ADR-0072](adr/0072-an-agent-can-be-a-conversation-that-gypaete-draws.md).
  A prototype for Claude Code is there, off by default.
- A minimal editor for small touch-ups.
- Plugins.

Also expected, but not placed on the roadmap yet:

- A package that is already compiled, so that installing Gypaete is a download:
  the first installation took 37 minutes and 4.4 GB. The owner put it off on
  2026-12-25: it is too early to distribute Gypaete.
- What was built for Claude Code first, brought to Codex and to the agents that
  come after it. The owner chose that order on 2026-12-24: one agent done
  well, then the others once Gypaete is more finished.
- Gemini CLI and OpenCode adapters. They come after Codex; where exactly
  depends on how cheap the second adapter turns out to be in milestone 2.
- An iOS client, reusing the shared client core built for Android.

What is small, thought through and put off is in [backlog.md](backlog.md).
What is neither planned nor expected, and only kept so that it is not lost,
is in [ideas.md](ideas.md).
