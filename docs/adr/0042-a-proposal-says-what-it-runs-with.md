# ADR-0042: A proposal says its agent, model and effort, and the user can change them

- Status: Accepted
- Date: 2026-12-24
- Refines: [ADR-0025](0025-the-daemon-knows-which-agents-are-offered.md),
  [ADR-0031](0031-an-agent-proposes-a-session-for-what-is-off-topic.md) and
  [ADR-0038](0038-a-request-goes-to-the-agent-on-its-subject.md)

**In short.** Whoever proposes a session always names an agent, a model and
an effort. The user reads them before "Start", which uses them as they are,
and can change them from an arrow beside it. The models that can be chosen
are a short list of ours for Claude Code, and the list Codex keeps for its
account.

## Context

With ADR-0031 the daemon chooses the agent of a proposal, the one that
proposes, and the model is named only when the task "clearly calls for
another one". The window shows a model only then, and never an effort. On
2026-12-24 the owner asked to see all three before starting, to judge what it
costs and whether it is enough for the task, and to be able to change them.

What the programs take, looked up on 2026-12-24:

- Claude Code 2.1.347 has `--model`, with an alias or a full name, and
  `--effort`, with `low`, `medium`, `high`, `xhigh` or `max`. It has no
  command that lists its models. Its documentation gives the aliases `fable`,
  `opus`, `sonnet` and `haiku`, each for the latest model of its kind, and
  the five levels for all four on the Anthropic API. It warns about an effort
  it does not know, and starts at the default one.
- Codex 0.177.4 has `--model` and no option for the effort. The help of
  `codex exec` names `-c model_reasoning_effort` for it. The same help calls
  `-c` deprecated, and names no other way for this key. Tried that day with
  `low`, `codex exec` said "reasoning effort: low".
- The models of Codex depend on the account. It keeps the ones it was told of
  in `models_cache.json`, in its own directory, each with a description, its
  efforts, the default one, and whether it is to be listed. `codex debug
  models` prints the same.
- Only these two agents can be given a first message (ADR-0031). Mistral Vibe
  3.2.2 has arguments for all three: the message, `--model` and `--thinking`.
  OpenCode 2.5.1 takes a message with `--prompt`, but a model only in its
  minimal interface, `opencode mini`. Neither was tried, and Gypaete hears
  nothing from either (ADR-0025).

## Decision

**The three are always said.** `gypaete propose` takes `--agent`, `--model`
and `--effort`, and refuses `--in` and `--name` without all of them. `--to`
takes none: that agent runs already.

**The agent that proposes is told what there is to choose from when it needs
it**, in the answer of `gypaete propose` alone, after the worktrees: the
agents the user kept (ADR-0025) that can be given a first message, the models
of each with what they are for, and their efforts. It is told to take the
least that does the task well, and that the user judges it by its cost.
Nothing is added to what conversations are told at their start.

**It proposes its own agent, unless the user named another one.** An agent
knows little of what the others are good at or cost, and the hooks, skills and
permissions of the user are those of one agent. What it weighs is the model
and the effort. When its own is not kept, or takes no first message, it is
told to take the one the user prefers. The user can take another from the
arrow.

**`gypaete-agents` knows the models of each agent, and `ListAgents` gives
them** to the window and to the command line alike. For Claude Code it is a
list in our code, of the four aliases, each standing for the latest model of its
kind. For Codex it is what its own file has to be listed, read when the agents
are asked for, and only the latest of each kind: see below. No program is run
to find out, as in ADR-0025.

**The daemon refuses what cannot be started**: an agent that is not kept or
takes no first message, and an effort the model does not have. A model that
is not in the list is taken in when it is written as one: the user may have
asked for a precise version.

**Codex lists the latest of each kind.** Its models have the version in their
names, and no alias for the latest of a kind: `gpt-6.2-sol` is the 6.2 of Sol,
and `gpt-6-sol` and `gpt-5.6-sol` are older ones that its file still lists.
The file has no field for the kind or the generation. What it has is the
version in the name, and `priority`, the place of the model in the list Codex
shows, where the newer one of a kind comes first. A model is left out of what
the agent is told only when another of its kind is newer by its name and ranked
earlier by Codex: where the two disagree, or a name is not of the shape
`gpt-<version>-<kind>`, the model stays. Looked up on 2026-12-25 with Codex
0.177.4, with `codex debug models`: of 12 models listed, 5 remain, for Astra,
Sol, Terra and Luna, and `gpt-5.5`, which has no kind. The name given to
`--model` is the one of the latest model when the list is read, as Codex has
no alias for it: a proposal made before a new model comes keeps its name.

**"Start" starts what is shown.** Changed or not, the choice goes with the
request that starts the proposal. It is kept by the window until then, for
that proposal only, and changes neither the proposal nor what is proposed
next. Another agent brings its first model, and keeps the effort if that
model has it. All of it is the same in a new worktree and in one that is
there.

**The button says what it starts, in the color of the agent**: "Start Opus,
high", in the color its tabs have. The color is that of the program that runs,
and not of who made the model: the same model can be had from two agents, with
two accounts. The arrow opens a menu, which stays open while things are
chosen. The owner chose this among three drawings on 2026-12-24.

**The machine will be one more choice behind the same arrow** (milestone 4).
Nothing is built for it.

## Consequences

- One look says what a session will use, and one click still starts it.
- Tried on 2026-12-24 with Claude Code 2.1.347 (Haiku 5.5) on a throwaway
  repository, asked to propose two sessions: it chose Haiku and `low` to
  rename a title, and Opus and `medium` for a bug nobody had understood, and
  its own agent for both.
- Whether the choice fits the task is judged by a model. No price is shown:
  Gypaete does not know what the account pays.
- An agent that passes something on reads some more lines, and types three
  options. One that forgets any is refused, and types it again.
- Our list for Claude Code has to follow its aliases. They name no version,
  so that a new model of a kind changes nothing here.
- The file of Codex is its own, with no promise that it stays, nor that its
  names and its order keep telling which model is the latest of a kind: a model
  that the rule cannot tell about stays, so that it errs towards a longer
  list. When it cannot be read, no model of Codex is listed: one can still be
  proposed by its name, and the menu offers that one only. The effort relies on
  an option that is called deprecated.
- Purple is no longer the color of every main button: this one has that of its
  agent. The magenta of Codex is close to it in the light theme, and the grey
  of OpenCode looks like a button that cannot be used, which is to be dealt
  with when that agent can be proposed.
- OpenCode and Mistral Vibe are not proposed. Each needs its first message to
  be tried, and a way to list its models.
- `CLAUDE_CODE_EFFORT_LEVEL`, or a limit of the organization, comes before
  `--effort`: the session then runs with another one than what is shown.
- A `gypaete` that runs since before says no effort, and maybe no model. Its
  proposals are still taken in: the button then only says "Start", and the
  menu that the model is "its usual one". A window does not show the arrow
  with a daemon from before, which would ignore the choice.

## Alternatives considered

- **Options that can be left out**, with the default of the agent. Nobody
  would be refused. The user would not know what runs, which is what they
  asked for.
- **Running `codex debug models`**, instead of reading its file. It is a
  command, but one for debugging, and a program that is run each time agents
  are listed.
- **A list of the models of Codex in our code.** It would be wrong for some
  accounts, and with each new model.
- **Changing the proposal itself in the daemon.** Every window would show the
  change. It is made seconds before "Start", by one person.
- **The agent that fits the task best**, whichever it is. It could spare the
  account that is nearly used up. The one that proposes knows neither that nor
  the others, and would guess.
- **Only named levels, such as "light" or "thorough".** Simpler to choose
  from. It hides what is paid for.

## References

- [Claude Code, model configuration](https://code.claude.com/docs/en/model-config),
  read on 2026-12-24
- `claude --help`, `codex --help` and `codex exec --help`, of the versions
  above
