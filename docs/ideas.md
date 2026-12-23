# Ideas for later

What is written here is not planned. It is not on the [roadmap](roadmap.md),
it has no milestone, and the [architecture](architecture.md) does not make
room for it. It is kept so that an idea that was thought through is not lost,
and so that nobody builds it by mistake: an idea comes back when the owner
puts it on the roadmap, not before.

What is expected but not scheduled yet, such as a scroll position for each
client, is not an idea in this sense: it is listed at the end of the roadmap.

## Conversations between agents

Taken off the roadmap by the owner on 2026-12-23, to keep to the base of the
tool first: sessions, worktrees, status, review, remote access. It was
milestone 5, under the name of inter-agent rooms.

The scenario it answers: you discussed a design separately with two agents,
they reached different conclusions, and you want them to settle it and give
you one consolidated answer. Each agent keeps the full context of its own
conversation with you, which is the point of using existing sessions rather
than starting new ones. The stated risk is that two agents talking to each
other never stop.

How it would work was decided when it was planned, and that decision stands
as the design to start from:
[ADR-0011](adr/0011-mediated-rooms-for-inter-agent-communication.md). In
short, a room is a bounded conversation between sessions that already exist,
and the daemon is its only router:

```mermaid
sequenceDiagram
  participant U as User
  participant D as Daemon
  participant A as Agent A (rapporteur)
  participant B as Agent B
  U->>D: open room: A and B, instruction, round budget
  D->>A: instruction and reply instructions, typed into A's terminal when A is idle
  A->>D: reply, through the CLI
  D->>B: A's message, typed into B's terminal when B is idle
  B->>D: reply, through the CLI
  Note over D: one round used
  loop until both agree or the budget is used up
    D->>A: B's message
    A->>D: reply
    D->>B: A's message
    B->>D: reply
  end
  D->>A: write the summary, remaining disagreements included
  A->>D: summary
  D->>U: summary and full log
```

- The daemon types a message into the terminal of its recipient when the
  hooks of that agent report it idle, and the agent replies by running a
  command. Agents never address each other.
- One message is delivered to one participant at a time, each room has a
  budget of rounds and each turn a time limit, so the exchange is bounded
  whatever the agents write.
- The room ends when all agree or when the budget is used up. One participant
  then writes the summary, with what remains open.

What it would rest on exists since milestone 2: the status that tells when an
agent is idle. Nothing of the rooms themselves was built.
