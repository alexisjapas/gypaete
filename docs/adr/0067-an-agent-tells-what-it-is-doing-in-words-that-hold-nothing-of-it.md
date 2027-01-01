# ADR-0067: An agent tells what it is doing, in words that hold nothing of what it is given

- Status: Accepted
- Date: 2026-12-31
- Refines: [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md) and
  [ADR-0015](0015-clients-pull-grid-updates.md)

## Context

The page of a project ([ADR-0065](0065-a-project-opens-on-a-page-of-its-own.md))
shows its topics as a graph, and the owner wants to see the agents work on
them as it happens. Gypaete knows that an agent is at work, and since when: that
is the same for ten minutes. What changes is the tool it uses, and Claude Code
already tells it: the hook of `PreToolUse` runs before each one and is given
the name of the tool and all that the tool is given. ADR-0017 reads it to know
that the agent is active, and drops the rest.

What a tool is given can hold anything: the content of a file, a password on a
command line, a key in an address. The page can be on a screen that somebody
else sees, and on the other computer of the user.

Hooks can come many times in a second, from several agents at once. A client that
does not show them has no use for them.

## Decision

**The hook makes a few words of it, before anything leaves its process.** They
say the kind of the tool, and at most:

- the **name of a file**, without its folder ("Edits view.rs"), and the number of
  a decision record instead of its name ("Reads ADR-0053");
- for a command, **words of a closed list that is in our code**
  (`crates/gypaete-agents/src/doing/programs.rs`): the common programs of
  developers ("Runs ls") and, for some of them, their usual tasks ("Runs cargo
  test").

**What is shown of a command is the entry of that list, never a part of the
command.** The command is only looked at to choose the entry. A program that is
not in the list is "Runs a command", and a task that is not is left out: `git
hunter` is "Runs git". So is a command where something computed, an array or a
text given in place comes before the program. The shell is read roughly, and a
mistake there can only choose a wrong entry, not let out what was typed.

The name of a file loses the characters that are not seen or that turn the
direction of the text, as they can make it look like another one.

Nothing else is taken from what the tool is given: no argument, no variable, no
address, no question, no content. A tool that is not known is "Uses a tool", as
the name of one that was added can say more than its user would.

**What an agent waits for is not said with it.** A permission that is asked shows the
command, and one has to read it to answer: it is in the panel of what waits and in
the list, as before. The cards, the agents at work and the working trees of the page
say "Waits for you".

**Only what the agent of the session does itself is told.** What a sub-agent does
carries its name, and is left out: the main agent "Hands work to a sub-agent".

**It is only true now, and only in memory.** The daemon keeps the last words of
each session until its turn ends. It does not give them to the host of the
session, which keeps the status, writes them to no file and to no log, and they
are never in a file of a topic
([ADR-0066](0066-each-topic-of-a-project-is-a-small-file-of-its-repository.md)).

**A client asks for the next state when it can show it**, as it does for the
frames of a terminal. It says the last one it has seen; the daemon answers at once
if there is another, and otherwise once there is. What happened in between is not
told. The window asks after it has drawn a page that shows it, so a burst costs one
answer for each frame at most, and nothing is sent when no such page is seen.

**Claude Code first.** The other agents show their status only, as does Claude Code
in a session whose daemon is from before.

## Consequences

- One sees whether an agent goes on or goes round in circles, without opening its
  terminal.
- The words stay until the next tool: an agent that thinks for a minute after an
  edit is still said to edit. "At work" is what the status says; this is what it
  did last.
- They say less than they could: "Runs a command" for the scripts of a project, for
  a program that is not common, and where the shell is used in a way that is not
  understood. The error is on the side of silence.
- The name of a file can itself say something. It is shown on the computers of the
  user only, whose clients can read the terminal of the agent as well.
- The hook does a little more work, in the same process
  ([performance.md](../performance.md)).
- Whoever adds a tool or a program to the lists decides what can be seen on a
  screen. A test runs many odd commands and checks that all it gets is in the list.

## Alternatives considered

- **The words of the command itself, when they are plain**: any name of a program and
  any lowercase task. It was built first. A review found ten commands, with arrays,
  nested quotes or texts given in place, that let a secret out as the name of a
  program. Refusing each of them is to write a shell, and to miss the next one.
- **The description the agent gives with each command** ("Show the working tree
  status"). It reads better, and it is free text: nothing says what is in it.
- **The words of a permission that is asked** (`status_detail`), which show the
  command. The user has to read the whole of it to answer; here nobody asked
  anything.
- **An event to every client that subscribed.** Simple, and each client, the icon
  and the other computer included, would be woken up several times in a second for
  something it does not show.
- **In the status that the host keeps.** It would survive a restart of the daemon,
  which is worth nothing for what is only true now, and hosts of an earlier build
  would keep the words as the detail of the status after the turn is over.
- **Reading the transcript of the conversation**, which has everything. It would be
  read again and again, and holds all that must not be shown.

## References

- [Claude Code hooks reference](https://code.claude.com/docs/en/hooks)
- `crates/gypaete-agents/src/doing.rs`, whose tests hold what is never told
