# ADR-0048: The limits of an account come from the status line of its agent, and the daemon keeps the last word

- Status: Accepted
- Date: 2026-12-25
- Refines: [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md),
  whose settings given at launch it adds a status line to

**In short.** Claude Code tells the limits of the subscription, what is used of
the five hours and of the week and when each starts again, to its status line
only. Gypaete gives it a status line of its own at launch, which reports them
to the daemon and then runs the status line the user had, so that theirs is
still shown. The daemon keeps, for each agent, what the last session that
heard something new said, in memory, and tells the windows. Nothing is asked
of a provider and nothing is read on a timer: what is shown dates from the
last answer of an agent, and says so.

## Context

The owner asked on 2026-12-25 to see, for each agent they use, what is left of
their subscription: what they can still do, and when it comes back. Not what
it costs, nor the processor or the memory.

What was observed on 2026-12-25 with Claude Code 2.1.347:

- Its status line is a command, set in the settings (`statusLine`), that it
  runs once a session starts and again after each answer of the model, and on
  a few other changes, and which is given one JSON object on its standard
  input. Once the session had one answer, that object held
  `"rate_limits":{"five_hour":{"used_percentage":22,"resets_at":1798161000},
  "seven_day":{"used_percentage":12,"resets_at":1798664400}}`; before it, it
  had none. Its documentation
  (<https://code.claude.com/docs/en/statusline>, read on 2026-12-25) says
  that they are only there with a subscription, that each window can be
  missing, that a window is dropped once its time is past, that the time is
  in seconds since the Unix epoch, and that the status line is run again at
  most every 300 ms.
- No hook is given them: the input of `SessionStart`, `PostToolUse` and
  `Stop`, logged on the same run, had none, and the hooks' documentation
  names none.
- There is one status line. Settings given with `--settings`, which is how
  Gypaete gives its hooks (ADR-0017), come before those of the user and of
  their projects: a status line given there takes the place of theirs, which
  is no longer shown.
- What is given to the status line also has `cost.total_api_duration_ms`, the
  time spent waiting for the model in the session, which only grows with an
  answer.

Codex 0.177.4 writes its limits in the files of its sessions
(`~/.codex/sessions/…/rollout-*.jsonl`, events `token_count`, with
`rate_limits.primary.used_percent`, `window_minutes` and `resets_at`). The
schemas of what it gives its hooks, which it carries, forbid any other field,
and have no limits. It has a status line, made of items of its own, that runs
no command.

The limits are those of the account: several sessions of Claude Code say the
same thing, each as it was when it last had an answer. An agent that waits
for the user runs its status line again for other reasons, with what it knew
then.

The project has no timer that looks at a state ([AGENTS.md](../../AGENTS.md)).

## Decision

**Gypaete gives Claude Code a status line.** The settings written at launch
(ADR-0017) hold `statusLine`, whose command is `gypaete status-line claude`.
It reads what Claude Code gives it, and reports the limits it finds there to
the daemon, with the session it runs in (`GYPAETE_SESSION`), as a hook does:
one exchange, never longer than the patience of a hook, and a report that
fails is only logged.

**The status line of the user is still theirs.** At launch, Gypaete looks
for the one the agent would have shown: in the settings given on its command
line, then in those of the project (`.claude/settings.local.json`, then
`.claude/settings.json`), then in those of the user (`CLAUDE_CONFIG_DIR`, or
`~/.claude`). It keeps that one's other settings and gives its command after
`--then`: Gypaete's status line runs it by the shell, with the same input,
and its output and exit are those of Gypaete's. Without one, Gypaete's shows
nothing. One that the user sets up while the agent runs is shown from its
next start on. One of an administrator comes before Gypaete's, and Claude
Code shows it: no limit is then known.

**A report says what was used of each window.** `Usage` gives the agent, and
for each limit how long its window lasts in minutes, the share that is used
in percent and when it starts again. It is not tied to the names Claude Code
gives its two windows: Codex's lasts 30 days. A limit of spending, which only
a gateway of a company sets, is left out.

**The daemon keeps the last word for each agent.** It keeps, by agent, the
last thing said of each window, and when it was told. A report also carries a
mark, which for Claude Code is the time spent waiting for the model: a
session whose mark has not changed since its last report heard nothing new,
and what it says again is not taken, so that an agent that waits never puts
back what an agent that works said after it. A window a report does not speak
of is left as it was. A session speaks only for the agent it runs. What the
daemon keeps is in memory only: after it is replaced, nothing is known until
the next answer of an agent.

**The windows are told.** `UsageChanged` tells the clients that subscribed
that something new was said, and `ListUsage` answers what is known. An agent
of which nothing is known is not there.

**What is shown says how old it is, and what happens at the reset.** Nothing
is asked of a provider, and nothing is looked at on a timer: what is shown
dates from the last answer of an agent, which is why the window says when it
was told. Once the time of a window is past, it started again: the window
shows all of it left, as what it knows for sure is only that it started
again, and that what was used since is not known; the next answer of an agent
says it.

**The window shows it in a bar under the terminal**, as the owner chose on
2026-12-25 among three places drawn for them: one gauge for each agent that
said something, in its color, for the limit of which the least is left, and
all of them under the pointer. The bar is not there while nothing is known.
The window draws again when the time of a limit comes, once, and at no other
time.

*Amended 2026-12-25: the owner asked for the gauge to show the share used, not
what is left, which read the wrong way round. It fills as it is used, and the
number beside it says "used".*

**Codex is not covered yet.** Its limits are only in the files of its
sessions, whose format it does not document. See the known gaps.

## Consequences

- Claude Code runs Gypaete's program once more after each answer: one small
  process and one exchange with the daemon, as a hook does.
- What the user's status line shows does not change, but it now runs under
  `sh`, as a child of Gypaete's: one process more, and the time of one report
  more before it is shown.
- The daemon has a new piece of state, small and only in memory.
- Claude Code keeps a line for its status line even when it shows nothing:
  without a status line of their own, the user loses one line at the bottom
  of its screen (seen with 2.1.347: its prompt is one row higher).
- A daemon from before refuses a report, which the status line passes over,
  and does not know `ListUsage`: the window then shows nothing. A window from
  before does not know `UsageChanged`, which it passes over, as every client
  does with a message it does not know.
- What is shown can be old while nobody works, and says so. Between a reset
  and the next answer, all of a window is shown as left, which is not true if
  the account was used elsewhere meanwhile, on the web or on another machine.
- A credit that gives back part of a window is shown once an agent answers
  after it, like any other change.

## Alternatives considered

- **Ask the provider.** Claude Code and Codex know an address of their
  providers that answers the limits, with the token of the user's login.
  Gypaete would have to read that token, and to ask on a timer: it reads no
  token and has no timer.
- **Read the files of the sessions of Codex.** It is what Codex has, and would
  need no setting. It ties Gypaete to a format Codex does not document, and
  would read files that hold the whole conversation. Not for now.
- **Keep the limits in each session.** Each session would say its own,
  different from the next one, and the user would have to pick: the limits
  are those of the account.
- **Keep the largest share seen in a window.** It would also stop an agent
  that waits from putting back an older value, without a mark. A credit that
  gives back part of the week would then never show, for days.
- **Leave the user's status line out, or give none when they have one.** The
  first takes from them what they chose to see; the second knows nothing of
  their limits.

## References

- [ADR-0017](0017-agent-status-from-hooks-given-at-launch.md): settings given
  at launch, and hooks that report to the daemon.
- [ADR-0027](0027-codex-is-given-its-hooks-and-their-trust-at-launch.md): the
  hooks of Codex.
- Claude Code, status line: <https://code.claude.com/docs/en/statusline>.
