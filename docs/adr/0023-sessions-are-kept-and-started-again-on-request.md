# ADR-0023: Sessions are kept on disk, and started again on request

- Status: Accepted
- Date: 2026-12-23
- Refines: [ADR-0002](0002-daemon-per-machine-with-thin-clients.md),
  [ADR-0016](0016-the-session-host-owns-the-terminal-state.md),
  [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  [ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)

## Context

A session is its host: the process that holds the pseudo-terminal, the
program and the state of the terminal
([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). The list of
sessions was the list of the hosts that run. Once the hosts are gone, after
"Stop everything" in the icon of the notification area
([ADR-0022](0022-an-icon-in-the-notification-area-as-a-client-of-its-own.md)),
a logout or a restart of the machine, nothing was left: the next window
listed no session.

On 2026-12-23 the owner asked for sessions to be kept from a full stop to
the next time Gypaete is opened: the agents and the plain terminals alike,
with what the terminals showed. A session is not to start by itself if that
costs something, but a click on it must start it, with as little as
possible to see of the moment in between.

The facts that bound what can come back:

- A process cannot be brought back. What ran in a shell, and the variables
  of that shell, are gone with it.
- Claude Code takes a conversation up again: `claude --resume <identifier>`,
  under the same identifier unless it is given `--fork-session`. Each of
  its hooks tells that identifier, as `session_id`. Both were read on
  2026-12-23, in the help of Claude Code 2.1.347 and in what its hooks were
  seen to send for
  [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md). A
  conversation taken up again by Gypaete was not tried with the real
  Claude Code: the tests use a stand-in for it.
- Starting has a cost. On the machine of the owner, on 2026-12-23, one
  running Claude Code held about 235 MB of memory and one host about 7 MB,
  each read once.
- The runtime directory does not outlast a restart of the machine where it
  is under `$XDG_RUNTIME_DIR`. The data directory does
  ([ADR-0018](0018-git-is-the-record-of-worktrees.md)).
- A machine that shuts down tells its processes to terminate, with a
  signal, and ends those that are left a while later.

## Decision

**The daemon keeps a record of each session, in the data directory, from
the moment it knows the session.** The record is what is needed to start
the session again: its identifier, its name, the command that was asked
for, whether that was the shell of the user, its agent and the conversation
the agent is in, its directory, its repository and its worktree, when it
was created, and the last title its program gave it. The records of one
runtime directory are one JSON file,
`sessions/<runtime directory>/sessions.json`, written beside itself and
renamed. Only the thread that owns the state of the daemon changes them,
and a thread of their own writes the file, so that no key that is typed
waits for a disk.

**A session that has a record and no host is stopped.** It is listed with
the others, and says so. A host that ends without having been asked to
close its session leaves it stopped. "Stop everything" stops the sessions
and no longer forgets them. Closing a session is what forgets it, running
or stopped.

**A shell that is left closes its session.** The owner expects a terminal to
go away with `exit`, as everywhere else. The daemon closes the session of the
shell of the user when that shell ends with an exit code. One that a signal
ended was not left, which is how bash ends when the machine shuts down: it
is kept, to come back. So is any other program that ends, whose last screen
is what there is to read.

**So does an agent that is left**, which the owner asked for the same day. An
agent was left when it ends with the exit code 0. Claude Code 2.1.347 and
Codex 0.177.4 were run for it on 2026-12-23: both end with 0 when they are
left by their command or by Ctrl+C twice. Told to terminate or hung up on,
Claude Code ends with 143 or 129 and Codex by the signal: their sessions are
kept. So is one that failed, and one that was asked to print an answer and
end, as `claude --print` and `codex exec` are. This is for the agents that
have an adapter. The conversation is not lost with the session: it is the
agent that keeps it.

**A stopped session is started again when a client asks for it, and never
by itself.** `StartSession` is the request. The window sends it for a click
on the line of the session, or for Enter where its terminal would be;
`gypaete attach` sends it before it attaches. Going through the list with
the keyboard starts nothing.

**What is started is decided by the daemon, from the record:**

- An agent goes on with its conversation. For Claude Code the command is
  the one that was asked for, without its first request and without what
  chose a conversation, and with `--resume <conversation>`. The options that
  are kept are a list in the adapter of the agent: an option that is not in
  it is left out.
- The shell of the user is a new shell, in the same directory.
- Any other program would do again whatever it did: a build, a deployment.
  It is started behind `gypaete run-again`, which asks in the terminal of
  the session and runs the program when Enter is pressed. No client has to
  ask the question, and the protocol has nothing for it.

**The host keeps what its terminal holds when it ends on request.** The
history and the screen are written to
`sessions/<runtime directory>/<session>.terminal` as the bytes that would
print them again: text, and the sequences that set colours and styles. The
host writes the file when it is asked to close and when it is told to
terminate; the daemon removes it when the session is closed. The next host
of the session gives the file to its emulator before it starts the program:
the terminal shows what it showed, and the program writes below.

**The daemon and the hosts end in order when they are told to terminate**
(`SIGTERM`, `SIGHUP`, `SIGINT`): the daemon as when it is asked to stop,
with the titles of its sessions written first, and each host after having
kept its terminal.

## Consequences

- The list of sessions survives a full stop and a restart of the machine,
  and so does what each terminal showed. An agent is back in its
  conversation after one click.
- Nothing runs before it is asked for: opening Gypaete after a restart
  costs no more than listing.
- It is not the process that comes back. A program that ran inside a shell
  is not started again, and what a full-screen program drew on the alternate
  screen is not kept: only the main screen and its history are. The modes a
  program had set and the place of the cursor are not kept either: the
  program sets them again when it starts.
- What a terminal showed is now on disk, readable by the user alone, until
  the session is closed. A secret that was printed in a terminal is in that
  file. The owner accepted it on 2026-12-23: their disk is encrypted, and
  Claude Code keeps its conversations the same way. A setting that keeps the
  sessions without what they showed can come later.
- Keeping a terminal costs little. With a history that is full, 10,000 lines
  of 80 coloured columns, the file is 1.3 MB; stopping the session took 36 ms
  against 17 ms for one almost empty, and starting it again until it was seen
  34 ms against 8 ms. A few trials on the machine of the owner, on
  2026-12-23. Nothing is written while a session runs.
- Only an end that is announced keeps the terminal. After a power cut, or a
  process that is killed outright, the session is still listed, and its
  terminal starts from what the stop before left, or from nothing.
- The record is a file of our own, read whole and written whole. It is to
  move into the database with the list of repositories when there is one
  ([ADR-0018](0018-git-is-the-record-of-worktrees.md)).
- The list of the options Claude Code is started again with has to follow
  Claude Code. An option it does not hold is dropped, which is the safe
  side: the conversation still opens.
- A host started by a build from before this decision keeps nothing: its
  session comes back in the list, with an empty terminal.
- Identifiers are not handed out twice across a restart of the machine: the
  daemon takes the next one above every record, whatever the counter of the
  runtime directory says.
- Each agent adapter now has two things to say: how to start the agent so
  that it reports, and how to take its conversation up again.

## Alternatives considered

- **Start every session again when the daemon starts.** Nothing to click,
  and no moment in between at all. Every agent would then hold its memory
  whether it is looked at or not, and a program would run again without
  anyone having asked. The owner chose to start on request.
- **Keep the bytes the program wrote and replay them.** Exact, modes and
  alternate screen included. The file grows without bound, and replaying
  rings the bells, sets the clipboard and answers the queries again. What
  the emulator holds is bounded by its history.
- **Write the cells of the emulator in a format of our own.** Exact too,
  with the cursor and the modes. The file would then depend on the emulator
  and on its version. Plain terminal output is read by any version, and by
  `cat`.
- **Write the terminal now and then, to survive a power cut.** It needs a
  timer, which this code base does not have, or a write at each change. An
  announced end is the common case; the other is left out.
- **Encrypt what the terminals showed**, with a key in the keyring of the
  desktop. It would protect a copy of the files, as in a backup. It would not
  protect from a program of the same user, which can ask the keyring too, and
  a machine without a desktop has no keyring. The encryption of the disk
  covers the machine that is stolen.
- **A database now.** It is where this state is planned to live. One list,
  read at startup and written on change, does not need it yet.
- **Checkpointing the processes**, as CRIU does. The only way to bring a
  running program back. It needs privileges, and does not hold across what
  a program has open outside itself. The architecture excluded it from the
  start.
- **`claude --continue`**, which takes up the latest conversation of the
  directory. No identifier to keep. Two agents in one directory would open
  the same conversation.
- **Let each client ask whether a program is to run again.** A question in
  the window reads better than a line in the terminal. Each client would
  need it, and the protocol a way to answer.

## References

- [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference),
  for `--resume`; the help of version 2.1.347 was read on 2026-12-23.
- [docs/architecture.md](../architecture.md#sessions-and-survival), for what
  exists and what was tried.
