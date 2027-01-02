# ADR-0072: An agent can be a conversation that Gypaete draws, and its terminal stays

- Status: Accepted
- Date: 2027-01-01
- Note: since 2027-01-02 the conversation is the default of the window for Claude
  Code, and the terminal the choice
- Refines: [ADR-0003](0003-pty-first-agent-integration-with-hook-based-status.md),
  [ADR-0015](0015-clients-pull-grid-updates.md),
  [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  [ADR-0023](0023-sessions-are-kept-and-started-again-on-request.md)

**In short.** A session can run Claude Code without its terminal interface. The
program is the same, unmodified, and says what it does as messages; the host of
the session keeps them in a form of our own, and each client draws them at its
width. What one writes crosses as one message. The terminal stays the default,
and a conversation goes from one to the other. What carries it is not
documented by Anthropic: that is the risk, and the terminal is the way back.

## Context

On 2027-01-01 the owner asked for the screens of the agents to be drawn by
Gypaete, in its own look, and for what goes between two computers to be
messages rather than characters. ADR-0003 put this after v1, and
[ADR-0068](0068-a-session-has-the-size-of-the-window-it-is-used-from.md)
measured what the terminal costs: 109 kB of the network for an answer of 3.5 kB,
72 kB to type 114 characters.

**What is documented**, read that day. `claude -p` takes and gives JSON lines
([headless](https://code.claude.com/docs/en/headless)). The methods that answer
a permission, interrupt, or change the model are those of the Agent SDK, for
TypeScript and Python
([reference](https://code.claude.com/docs/en/agent-sdk/typescript)). The lines
the SDK exchanges with the program for them are not documented, nor is the
option that has permissions asked on them (`--permission-prompt-tool stdio`).

**What was tried** that day with the real Claude Code 2.1.358 and a small model,
in throwaway repositories, on one computer:

| | |
|---|---|
| Permission: allow, always allow, refuse with words | Works. Words alone are taken for the output of a tool: they have to be wrapped as the terminal does |
| Question of `AskUserQuestion`, plan to approve | Works, with an answer in one's own words |
| Interrupt an answer, or a command | Works, in about 0.02 s |
| Message sent while it works | Read after the step at work; can be taken back before |
| Sub-agents, tasks in the background | Each step is told; a task can be stopped; its end wakes the agent |
| 10 minutes limit on the background | Not while the input is open: with the limit set to 4 s, a task of 14 s ended and woke the agent |
| `/compact`, `/context`, `/usage`, skills, `/model`, `/effort`, modes | Work |
| Going back to an earlier message, and the files with it | Works, by requests that are not those of `/rewind` |
| Pictures, `@file` | Work |
| Our hooks, `gypaete tell`, `ask` and `ready` | Work as today |
| Limits of the subscription | Told in the messages. The status line is not run |
| Ended in the middle of a command, then `--resume` | Works. Nothing of what was said before is told again |
| From the messages to the terminal, and back | Works, same conversation. Both at once: each goes on without seeing the other, and the terminal warns |

**What is lost** without the terminal: `/rewind`, `/status`, `/help`, `/memory`,
`/permissions` and `/resume` answer that they are not available; `!command` goes
to the model instead of being run; the status line of the user is not shown; the
voice mode, the history and the key bindings of Claude Code are parts of its
terminal interface. **Not tried:** hours of work in one conversation, a login
that expires, signing in to an MCP server, Remote Control, workflows, and
anything between two computers.

**The subscription.** The
[terms](https://code.claude.com/docs/en/legal-and-compliance) let a person sign
in to the unmodified program with their subscription. They forbid a developer to
offer that login in their product, or to route requests through the plans of
their users. A local application that one runs for oneself is not named. The
[help page](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan)
says that `claude -p` signed in with a plan still draws from its limits (updates
of 2026-06-15 and 2026-10-07).

## Decision

**A session is a terminal or a conversation**, chosen when it is started. The
terminal is the default, and the only one for shells, for the other agents and
for what a conversation cannot do. Claude Code comes first.

**The host runs the program through pipes**, as it runs others in a
pseudo-terminal, and outlives the daemon and the windows the same way
([ADR-0016](0016-the-session-host-owns-the-terminal-state.md)). The adapter of
`gypaete-agents` turns the lines of Claude Code into our messages and back, and
nothing else knows them. A kind of line it does not know is passed over and
logged. Our hooks stay, for the status and for what an agent is told.

**The messages are ours, and name no agent.** A conversation is a list of
entries: what the user said, what the agent said, a step (read, search, change,
command, other, with what it gave), the end of a turn. Beside it is its state:
what it asks, what is at work beside it, what was sent and not read yet, the
model, the effort, what it may do, the commands it has.

**A client pulls, as for the screen.** It asks for what changed since the last
state it has, and is answered when something did. Text being written is sent as
what was added. A slow client gets fewer and larger pieces. The last entries
come first and older ones on request; a long output is cut, and asked for apart.

**What the user does is a request that is whole**: say, take back, interrupt,
answer what is asked, change the model or the mode, stop a task. Each message
carries an identifier its client chose, so that a connection that comes back
sends nothing twice. What is asked is answered once: the first client wins, and
the others see it.

**The host keeps the entries on disk**, in the directory where terminals are
kept, readable by the user alone, until the session is closed.

**Going from one to the other** stops the program and resumes its conversation
on the other side. What was said in the terminal is not read from the
transcripts of Claude Code, whose
[format is internal](https://code.claude.com/docs/en/sessions): the view shows
the requests and the last words of each turn, which our hooks are told, and says
that the rest is in the terminal.

**Gypaete asks whether a repository is trusted** before the first conversation
in it. `claude -p` does not ask, and runs the hooks of the repository.

**Gypaete never touches the login.** The program is the one the user installed,
unmodified. To sign in, they open the terminal. Before Gypaete is given to
others with this, Anthropic is asked in writing.

**First a prototype**, for a new session of Claude Code, behind a choice, with
what crosses between two computers measured before and after.

## Consequences

- Each client draws the conversation at its own width: the phone, and two
  windows at once, which ADR-0068 could not have.
- One types in a box of the window: no key waits for the network.
- Less crosses. An answer of 3.4 kB came in 202 pieces that compress to 4.1 kB,
  before what the network adds: an estimate on the bytes, not a measurement.
- What Gypaete says to an agent is given as a message. Today it is typed once
  the screen shows an empty line.
- **Claude Code can change these lines at any version.** What was observed is
  kept as tests, and a session whose first exchange fails is offered the
  terminal. Permissions have a documented way too, a `PermissionRequest` hook,
  which was tried: it is what is left if the option goes.
- **The documentation says that `--bare` will become the default of `-p`**, and
  that mode uses neither the login of the subscription nor hooks. If no option
  brings them back, this view ends for a subscription.
- Anthropic can change its terms or what counts on a plan. The terminal does
  not depend on any of this.
- What Claude Code adds to its interface does not show up here by itself: each
  thing has to be drawn. This is a second interface to maintain.
- The host is no longer free of anything specific to an agent, and a correction
  of the adapter reaches the sessions started after it.
- What was said is on the disk of Gypaete too, as the terminals are since
  ADR-0023.
- An older window shows a terminal with one line, that says to update it, and
  so does `gypaete attach`.

## Alternatives considered

- **Draw over the terminal, by reading its screen.** Nothing of Claude Code is
  lost. It breaks at each change of its interface, and ADR-0003 rejected it.
- **Read the transcripts as they are written.** They hold whole messages, and
  the terminal goes on running beside. Their format is internal, and what is
  open, a permission or a question, is not seen nor answered there.
- **The Agent SDK**, in a small program beside the host. Documented, and it
  follows Claude Code. It brings a second runtime, Node or Python, and the
  overview of the SDK asks products to use API keys. It is where to go if the
  lines change too often: our messages would not.
- **The Agent Client Protocol as our format.** One protocol for many agents.
  Claude Code does not speak it: an adapter made with the SDK does, so its costs
  come with it. What it has no word for would be lost or be ours anyway. An
  agent that speaks it can have an adapter later.
- **Remote Control of Claude Code.** Exists, and goes through Anthropic, for
  Claude Code only, outside of Gypaete.
- **Only make the terminal lighter.** Done in ADR-0068. It is still one width,
  and a key still crosses.

## References

- The drawings: "Agents as conversations", a canvas of the owner, 2027-01-01.
- [Answering permissions and questions](https://code.claude.com/docs/en/agent-sdk/user-input),
  [hooks](https://code.claude.com/docs/en/hooks),
  [command line](https://code.claude.com/docs/en/cli-reference).
- [Agent Client Protocol](https://agentclientprotocol.com) and its
  [adapter for Claude](https://github.com/agentclientprotocol/claude-agent-acp).
