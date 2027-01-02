//! Claude Code.
//!
//! Claude Code runs hooks given in its settings, and takes more settings on
//! its command line: `--settings <file-or-json>`. Hooks given that way are
//! added to those of the user, of the project and of the plugins, so nothing
//! is written to a file of theirs. Each hook receives one JSON object on its
//! standard input, and inherits the environment of the agent.
//!
//! Claude Code names each conversation, tells that name to every hook, and
//! takes it on its command line to go on with one: `--resume <name>`.
//!
//! What is relied on here was observed with Claude Code 2.1.347; the tests
//! hold what it sent, and its options are those its `--help` listed.

pub(crate) mod stream;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use gypaete_proto::{AgentEvent, AgentEventKind, AgentModel, Usage, UsageLimit};
use serde_json::{Map, Value, json};

use crate::doing::doing;
use crate::options::{Takes, kept, without_message};
use crate::{Agent, Conversing, EnvironmentEvent, PrepareError, Start, first_line, shell_word};

/// The models Claude Code can be asked for, by the names that stand for the
/// latest of each kind, and what they are for, as its documentation has it
/// (<https://code.claude.com/docs/en/model-config>, read on 2026-12-24). It
/// has no command that lists them.
const MODELS: &[(&str, &str, &str)] = &[
    ("fable", "Fable", "the hardest and longest-running tasks"),
    ("opus", "Opus", "most coding, and complex, multi-step work"),
    ("sonnet", "Sonnet", "lighter, well-scoped tasks"),
    ("haiku", "Haiku", "fast and efficient, for simple tasks"),
];

/// What `--effort` takes, and the one the latest models have where none is
/// given.
const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const USUAL_EFFORT: &str = "medium";

/// The file of the session's directory the settings are written to.
const SETTINGS_FILE: &str = "claude-settings.json";

/// The option that gives Claude Code more settings. When it is given twice,
/// the last one is the only one read.
const SETTINGS_OPTION: &str = "--settings";

/// How long Claude Code waits for one hook, in seconds. A hook answers in a
/// few milliseconds; this is for a daemon that does not answer at all.
const HOOK_TIMEOUT_SECONDS: u64 = 5;

/// The events a hook is installed for. `PreToolUse` and `PostToolBatch` are
/// the frequent ones: once per tool call and once per group of tool calls.
const EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PostToolBatch",
    "Notification",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
];

/// The events that keep the environment of the project as it is described.
/// What Claude Code watches and what it runs before its commands are
/// forgotten when it changes directory, and are given again then.
const ENVIRONMENT_EVENTS: &[(&str, u64)] = &[
    ("SessionStart", HOOK_TIMEOUT_SECONDS),
    ("CwdChanged", HOOK_TIMEOUT_SECONDS),
    ("FileChanged", LOADING_TIMEOUT_SECONDS),
];

/// How long an environment can take to be loaded, in seconds: it can have to
/// be downloaded or built. Claude Code does not wait for it.
const LOADING_TIMEOUT_SECONDS: u64 = 30 * 60;

/// The file of the session's directory that holds what changed in the
/// environment since the agent was started, and what the names of those that
/// go with it start with.
const ENVIRONMENT_SCRIPT: &str = "environment.sh";
const ENVIRONMENT_FILES: &str = "environment.";

/// Tells the hooks of [`ENVIRONMENT_EVENTS`] a file, whose content Claude
/// Code runs before each command.
pub(crate) const PREAMBLE_VARIABLE: &str = "CLAUDE_ENV_FILE";

/// What the description of a command starts with when the command does not
/// end by itself, as [`ABOUT_BACKGROUND_TASKS`] asks for. Claude Code tells a
/// server and a build the same way.
const SERVER_MARK: &str = "Server:";

/// What a turn starts with when a task in the background wakes Claude Code.
const TASK_NOTIFICATION: &str = "<task-notification>";

/// What Claude Code calls the watch it starts by itself on an artifact that
/// the agent published, followed by the address and by why it was started.
const ARTIFACT_WATCH: &str = "live updates for artifact ";

/// What Claude Code is told of the tasks it leaves in the background, for
/// those that never end not to show it at work for ever.
pub(crate) const ABOUT_BACKGROUND_TASKS: &str = "As long as a command you started in the \
    background runs, Gypaete shows its user that you are still at work, and does not say that \
    you are done. So when you start one in the background that does not end by itself, such as \
    a development server, a watcher or an application left open for the user, begin its \
    `description` with `Server:`: it is then not waited for. Never do so for one that ends, \
    such as a build or tests.";

/// The setting of the status line. Claude Code runs its command whenever
/// what it shows may have changed, chiefly after each answer of the model,
/// and gives it what it knows of the session, the limits of the account
/// among it: no hook is given those. There is one status line: the one of
/// the settings that come first, and those of its command line come before
/// those of the user and of their projects. Gypaete's own runs the one the
/// user had, so that it is still shown.
const STATUS_LINE: &str = "statusLine";

/// The command of Gypaete's status line, after the `gypaete` program, and
/// what comes before the command it runs after it.
pub(crate) const STATUS_LINE_COMMAND: &str = "status-line";
pub(crate) const THEN: &str = "--then";

/// Where Claude Code keeps the settings of the user, when the environment
/// does not say: in their home.
const CONFIG_VARIABLE: &str = "CLAUDE_CONFIG_DIR";
const CONFIG_DIRECTORY: &str = ".claude";

/// The windows of the limits of an account, as the status line names them,
/// and how long they last in minutes.
const LIMITS: &[(&str, u32)] = &[
    ("five_hour", UsageLimit::FIVE_HOURS),
    ("seven_day", UsageLimit::WEEK),
];

/// The option that makes Claude Code go on with a conversation.
const RESUME_OPTION: &str = "--resume";

/// The options a conversation that is taken up again is given anew, among
/// those it was first started with: those that say how the agent works.
///
/// Whatever is not here is left out ([`kept`]).
const KEPT_OPTIONS: &[(&str, Takes)] = &[
    ("--add-dir", Takes::Several),
    ("--agent", Takes::One),
    ("--allow-dangerously-skip-permissions", Takes::Nothing),
    ("--allowedTools", Takes::Several),
    ("--allowed-tools", Takes::Several),
    ("--append-system-prompt", Takes::One),
    ("--autocompact", Takes::One),
    ("--ax-screen-reader", Takes::Nothing),
    ("--bare", Takes::Nothing),
    ("--betas", Takes::Several),
    ("--brief", Takes::Nothing),
    ("--chrome", Takes::Nothing),
    ("--dangerously-skip-permissions", Takes::Nothing),
    ("--disable-slash-commands", Takes::Nothing),
    ("--disallowedTools", Takes::Several),
    ("--disallowed-tools", Takes::Several),
    ("--effort", Takes::One),
    ("--fallback-model", Takes::One),
    ("--ide", Takes::Nothing),
    ("--mcp-config", Takes::Several),
    ("--model", Takes::One),
    ("--no-chrome", Takes::Nothing),
    ("--permission-mode", Takes::One),
    ("--plugin-dir", Takes::One),
    ("--plugin-url", Takes::One),
    ("--restricted", Takes::Nothing),
    ("--safe-mode", Takes::Nothing),
    ("--setting-sources", Takes::One),
    ("--strict-mcp-config", Takes::Nothing),
    ("--system-prompt", Takes::One),
    ("--tools", Takes::Several),
    ("--verbose", Takes::Nothing),
];

pub(crate) fn models() -> Vec<AgentModel> {
    MODELS
        .iter()
        .map(|(name, label, about)| AgentModel {
            name: (*name).to_owned(),
            label: (*label).to_owned(),
            about: (*about).to_owned(),
            efforts: EFFORTS.iter().map(|effort| (*effort).to_owned()).collect(),
            usual_effort: USUAL_EFFORT.to_owned(),
        })
        .collect()
}

pub(crate) fn prepare(start: Start<'_>) -> Result<Vec<String>, PrepareError> {
    let (given, mut args) = take_settings(start.args);
    if !start.conversation.is_empty() {
        args = to_resume(&args, start.conversation);
    }
    let base = match given {
        Some(given) => read_settings(&given, start.cwd)?,
        None => Map::new(),
    };
    let program = start
        .hook_program
        .to_str()
        .ok_or_else(|| PrepareError::Path(start.hook_program.to_owned()))?;
    let command = format!("{} hook {}", shell_word(program), Agent::Claude.name());
    let mut hooks: Vec<_> = EVENTS
        .iter()
        .map(|event| (*event, command.clone(), HOOK_TIMEOUT_SECONDS))
        .collect();
    // A directory that is not text cannot be told: the agent goes without.
    if let (Some(cwd), Some(script)) = (
        start.cwd.to_str(),
        start.dir.join(ENVIRONMENT_SCRIPT).to_str(),
    ) {
        let command = format!(
            "{} keep-environment {} {} {}",
            shell_word(program),
            Agent::Claude.name(),
            shell_word(cwd),
            shell_word(script)
        );
        hooks.extend(
            ENVIRONMENT_EVENTS
                .iter()
                .map(|(event, timeout)| (*event, command.clone(), *timeout)),
        );
    }
    let status_line = status_line(&base, start.cwd, claude_directory().as_deref());
    let mut settings = with_hooks(base, hooks)?;
    settings.insert(
        STATUS_LINE.to_owned(),
        our_status_line(program, status_line),
    );

    let path = start.dir.join(SETTINGS_FILE);
    let Some(path_text) = path.to_str() else {
        return Err(PrepareError::Path(path));
    };
    let write = |source| PrepareError::Write {
        path: path.clone(),
        source,
    };
    // Settings can hold what the user put in theirs: for their eyes only.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(start.dir)
        .map_err(write)?;
    // What changed since the agent was started the last time is in the
    // environment it is started with now.
    let left = fs::read_dir(start.dir).map_err(write)?;
    for file in left.flatten() {
        let name = file.file_name();
        if name
            .as_encoded_bytes()
            .starts_with(ENVIRONMENT_FILES.as_bytes())
        {
            let _ = fs::remove_file(file.path());
        }
    }
    let mut text = format!("{:#}", Value::Object(settings));
    text.push('\n');
    fs::write(&path, text).map_err(write)?;

    args.splice(0..0, [SETTINGS_OPTION.to_owned(), path_text.to_owned()]);
    Ok(args)
}

/// [`prepare`], for it to run without its terminal. What it is asked first is
/// taken out of its arguments: it reads its messages on its standard input.
pub(crate) fn prepare_conversation(start: Start<'_>) -> Result<Conversing, PrepareError> {
    let (given, first) = without_message(start.args, KEPT_OPTIONS);
    let mut args = prepare(Start {
        args: &given,
        ..start
    })?;
    args.splice(
        0..0,
        stream::OPTIONS.iter().map(|option| (*option).to_owned()),
    );
    Ok(Conversing {
        args,
        // It was asked already when it takes its conversation up again.
        first: if start.conversation.is_empty() {
            first
        } else {
            String::new()
        },
    })
}

/// Whether arguments say how far Claude Code goes without asking.
pub(crate) fn chooses_mode(args: &[OsString]) -> bool {
    args.iter().filter_map(|arg| arg.to_str()).any(|arg| {
        arg == "--dangerously-skip-permissions"
            || arg
                .strip_prefix("--permission-mode")
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
    })
}

/// The arguments that take `conversation` up again, from those the agent
/// was first started with: the options of [`KEPT_OPTIONS`], then the one
/// that names the conversation.
fn to_resume(args: &[String], conversation: &str) -> Vec<String> {
    let mut args = kept(args, KEPT_OPTIONS);
    args.extend([RESUME_OPTION.to_owned(), conversation.to_owned()]);
    args
}

/// Removes the settings option from the arguments, and returns the value
/// Claude Code would have read: the last one.
fn take_settings(args: &[String]) -> (Option<String>, Vec<String>) {
    let mut given = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            // What follows is no longer options.
            rest.push(arg.clone());
            rest.extend(args.cloned());
            break;
        }
        if arg == SETTINGS_OPTION {
            match args.next() {
                Some(value) => given = Some(value.clone()),
                // Left for Claude Code to complain about.
                None => rest.push(arg.clone()),
            }
        } else if let Some(value) = arg
            .strip_prefix(SETTINGS_OPTION)
            .and_then(|value| value.strip_prefix('='))
        {
            given = Some(value.to_owned());
        } else {
            rest.push(arg.clone());
        }
    }
    (given, rest)
}

/// Reads what the user gave to the settings option: JSON, or the path of a
/// file that holds some.
fn read_settings(given: &str, cwd: &Path) -> Result<Map<String, Value>, PrepareError> {
    let text = if given.trim_start().starts_with('{') {
        given.to_owned()
    } else {
        let path = cwd.join(given);
        fs::read_to_string(&path)
            .map_err(|error| PrepareError::Settings(format!("{}: {error}", path.display())))?
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(settings)) => Ok(settings),
        Ok(_) => Err(PrepareError::Settings(
            "they are not a JSON object".to_owned(),
        )),
        Err(error) => Err(PrepareError::Settings(error.to_string())),
    }
}

/// The directory of the settings of the user, as the environment of the
/// daemon has it. None in tests, which must not depend on the user.
fn claude_directory() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    match std::env::var_os(CONFIG_VARIABLE).filter(|value| !value.is_empty()) {
        Some(directory) => Some(PathBuf::from(directory)),
        None => Some(PathBuf::from(std::env::var_os("HOME")?).join(CONFIG_DIRECTORY)),
    }
}

/// The status line the agent would have shown without Gypaete: the one of
/// the settings given on its command line, else of the settings of the
/// project it starts in, local ones first, else of those of the user in
/// `user_directory`. As they are when it starts: one the user sets up
/// later is shown from the next start on. Those of an administrator come
/// before every other one, and before Gypaete's: they are left to Claude
/// Code.
fn status_line(
    given: &Map<String, Value>,
    cwd: &Path,
    user_directory: Option<&Path>,
) -> Option<Map<String, Value>> {
    let of = |settings: &Map<String, Value>| match settings.get(STATUS_LINE) {
        Some(Value::Object(line)) if line.get("command").is_some_and(Value::is_string) => {
            Some(line.clone())
        }
        _ => None,
    };
    let in_file = |path: PathBuf| {
        let text = fs::read_to_string(path).ok()?;
        match serde_json::from_str(&text) {
            Ok(Value::Object(settings)) => of(&settings),
            _ => None,
        }
    };
    let project = cwd.join(CONFIG_DIRECTORY);
    of(given)
        .or_else(|| in_file(project.join("settings.local.json")))
        .or_else(|| in_file(project.join("settings.json")))
        .or_else(|| in_file(user_directory?.join("settings.json")))
}

/// Gypaete's status line: the one of the user with its command run by
/// Gypaete's, or one that shows nothing.
fn our_status_line(program: &str, theirs: Option<Map<String, Value>>) -> Value {
    let ours = format!(
        "{} {STATUS_LINE_COMMAND} {}",
        shell_word(program),
        Agent::Claude.name()
    );
    let Some(mut line) = theirs else {
        return json!({"type": "command", "command": ours});
    };
    let their_command = line
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let command = format!("{ours} {THEN} {}", shell_word(their_command));
    line.insert("command".to_owned(), Value::String(command));
    Value::Object(line)
}

/// What the agent says of the limits of its account in what it gives its
/// status line. `None` when it says nothing of them, as before its first
/// answer and for an account that has no subscription.
pub(crate) fn usage(payload: &[u8]) -> Option<Usage> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let said = payload.get("rate_limits")?;
    let limits: Vec<UsageLimit> = LIMITS
        .iter()
        .filter_map(|(name, minutes)| {
            let limit = said.get(name)?;
            Some(UsageLimit {
                minutes: *minutes,
                used_percent: limit.get("used_percentage")?.as_f64()?,
                resets_at: limit.get("resets_at").and_then(Value::as_i64).unwrap_or(0),
            })
        })
        .collect();
    if limits.is_empty() {
        return None;
    }
    // The time spent waiting for the model grows with each of its answers,
    // and only then: a status line shown again for anything else gives
    // the same.
    let waited = payload
        .pointer("/cost/total_api_duration_ms")
        .map(Value::to_string)
        .unwrap_or_default();
    Some(Usage {
        agent: Agent::Claude.name().to_owned(),
        limits,
        mark: format!("{waited} {said}"),
        told_at: 0,
    })
}

/// Adds hooks to settings, after the hooks that are already there. Each is
/// an event, a command and how long it can take, in seconds.
fn with_hooks(
    mut settings: Map<String, Value>,
    added: Vec<(&str, String, u64)>,
) -> Result<Map<String, Value>, PrepareError> {
    let hooks = settings
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(hooks) = hooks else {
        return Err(PrepareError::Settings(
            "their hooks are not a JSON object".to_owned(),
        ));
    };
    for (event, command, timeout) in added {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(groups) = groups else {
            return Err(PrepareError::Settings(format!(
                "their hooks for {event} are not a JSON array"
            )));
        };
        groups.push(json!({
            "hooks": [{
                "type": "command",
                "command": command,
                "timeout": timeout,
            }],
        }));
    }
    Ok(settings)
}

pub(crate) fn event(payload: &[u8]) -> Option<AgentEvent> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let text = |name: &str| payload.get(name).and_then(Value::as_str).unwrap_or("");
    // Empty for Claude Code itself, and the identifier of the sub-agent for
    // what one of its sub-agents does.
    let agent = text("agent_id");
    let own = agent.is_empty();
    // Every hook is told which conversation it is run for. It is another
    // one after `/clear`, and after a conversation was picked to go on
    // with: the last one told is the one the session is in. Only what
    // Claude Code itself does is taken to tell: a session is taken up
    // again where it was, not where one of its sub-agents was. Nor one
    // in which nothing may have been said, as it begins and as it ends:
    // until then Claude Code keeps nothing of it, and refuses to go on
    // with it. One that `/clear` began is kept at once, and is the one to go
    // on with: what was before was to be forgotten.
    let may_be_empty = match text("hook_event_name") {
        "SessionStart" => text("source") == "startup",
        "SessionEnd" => true,
        _ => false,
    };
    let conversation = if own && !may_be_empty {
        text("session_id")
    } else {
        ""
    };
    // The model, by its full name: Claude Code tells it to most hooks,
    // `UserPromptSubmit` and `SessionEnd` excepted. `/model` runs no hook,
    // so what it chose is told by the first tool call or end of turn that
    // follows. A sub-agent tells its own, which may be another one.
    let model = if own { text("model") } else { "" };
    let event = |kind| {
        AgentEvent::new(kind)
            .key(agent)
            .conversation(conversation)
            .model(model)
    };

    Some(match text("hook_event_name") {
        // After a compaction the session is where it was.
        "SessionStart" if own && text("source") != "compact" => event(AgentEventKind::Started),
        "UserPromptSubmit" if own => {
            event(AgentEventKind::TurnStarted).prompt(typed(text("prompt")))
        }
        "PreToolUse" if own => {
            let input = payload.get("tool_input");
            let field = |name: &str| {
                let field = input.and_then(|input| input.get(name));
                field.and_then(Value::as_str).unwrap_or("")
            };
            event(AgentEventKind::Active).doing(doing(text("tool_name"), field))
        }
        // A permission to give, a question to answer, a plan to approve:
        // sent as soon as the dialog is shown.
        "PermissionRequest" => event(AgentEventKind::Blocked).detail(asked(&payload)),
        // Sent a few seconds into a wait, and for the waits that have no
        // other event; it says nothing of what is waited for.
        "Notification" if text("notification_type") == "permission_prompt" => {
            event(AgentEventKind::Blocked)
        }
        // Every tool call of the group was run or refused: nothing it asked
        // for is waited for any more.
        "PostToolBatch" => event(AgentEventKind::Unblocked),
        "Stop" if own => {
            let tasks = awaited(&payload);
            let detail = match tasks[..] {
                [] => first_line(text("last_assistant_message")),
                [task] => format!("in background: {}", described(task)),
                _ => format!("{} background tasks", tasks.len()),
            };
            event(AgentEventKind::TurnEnded)
                .detail(detail)
                .background_tasks(u32::try_from(tasks.len()).unwrap_or(u32::MAX))
        }
        "StopFailure" if own => {
            event(AgentEventKind::TurnEnded).detail("The turn ended on an error.")
        }
        // The user stopped the turn, or refused a permission. What still
        // runs in the background is not told here.
        "Interrupt" if own => event(AgentEventKind::TurnEnded).detail("Interrupted."),
        "SessionEnd" if own => event(AgentEventKind::Ended),
        _ => return None,
    })
}

/// What the user typed, of what starts a turn. A turn that a task in the
/// background wakes starts with what Claude Code writes of that task, which
/// nobody typed.
fn typed(prompt: &str) -> &str {
    if prompt.trim_start().starts_with(TASK_NOTIFICATION) {
        ""
    } else {
        prompt
    }
}

/// The tasks a turn that ends leaves in the background and that wake Claude
/// Code once they end, with a turn of their own.
///
/// Those of another kind are left out: whether they end, and what follows
/// then, was not seen. So are the prompts that are scheduled for later
/// (`session_crons`): nothing is at work until then. So is the watch of an
/// artifact, which lasts as long as the session.
fn awaited(payload: &Value) -> Vec<&Value> {
    let tasks = payload.get("background_tasks").and_then(Value::as_array);
    let is_awaited = |task: &&Value| {
        let kind = task.get("type").and_then(Value::as_str).unwrap_or("");
        matches!(kind, "shell" | "subagent" | "monitor" | "workflow")
            && !described(task).starts_with(SERVER_MARK)
            && !is_artifact_watch(task)
    };
    tasks.into_iter().flatten().filter(is_awaited).collect()
}

/// Whether a task is the watch Claude Code keeps on an artifact.
///
/// Its description is all that tells it: a monitor the agent opened on a
/// WebSocket has the same type and no command either.
fn is_artifact_watch(task: &Value) -> bool {
    let field = |name: &str| task.get(name).and_then(Value::as_str);
    field("type") == Some("monitor")
        && field("command").is_none()
        && field("description").is_some_and(|what| what.starts_with(ARTIFACT_WATCH))
}

/// What a background task is, in the words of the agent, or else the command
/// it runs.
fn described(task: &Value) -> String {
    let field = |name: &str| first_line(task.get(name).and_then(Value::as_str).unwrap_or(""));
    ["description", "name", "command"]
        .into_iter()
        .map(field)
        .find(|what| !what.is_empty())
        .unwrap_or_else(|| "a task".to_owned())
}

pub(crate) fn environment_event(payload: &[u8]) -> Option<EnvironmentEvent> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let text = |name: &str| payload.get(name).and_then(Value::as_str).unwrap_or("");
    match text("hook_event_name") {
        "SessionStart" | "CwdChanged" => Some(EnvironmentEvent::Asked),
        "FileChanged" => Some(EnvironmentEvent::Changed(PathBuf::from(text("file_path")))),
        _ => None,
    }
}

pub(crate) fn environment_answer(
    payload: &[u8],
    watch: &[PathBuf],
    said: Option<&str>,
) -> Option<String> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let mut answer = json!({
        "hookSpecificOutput": {
            "hookEventName": payload.get("hook_event_name")?,
            "watchPaths": watch.iter().filter_map(|file| file.to_str()).collect::<Vec<_>>(),
        },
    });
    if let Some(said) = said {
        answer["systemMessage"] = said.into();
    }
    Some(answer.to_string())
}

/// What the `Stop` hook answers for the turn to go on with `note`: Claude
/// Code gives it to its model as the reason it was stopped from ending.
/// Nothing for the other hooks that end a turn, whose answer is not read.
pub(crate) fn told_at_end(payload: &[u8], note: &str) -> Option<String> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let name = payload.get("hook_event_name").and_then(Value::as_str);
    (name == Some("Stop")).then(|| json!({ "decision": "block", "reason": note }).to_string())
}

/// Claude Code gives its model what the hook adds with what the tools gave,
/// before it goes on (2.1.358). A sub-agent is not told: it would keep it for
/// itself.
pub(crate) fn told_at_step(payload: &[u8], note: &str) -> Option<String> {
    const EVENT: &str = "PostToolBatch";
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or("");
    let answer = json!({
        "hookSpecificOutput": { "hookEventName": EVENT, "additionalContext": note },
    });
    (text("hook_event_name") == EVENT && text("agent_id").is_empty()).then(|| answer.to_string())
}

/// The words are typed and the rest is pasted: Claude Code tells its model
/// apart what was pasted, as text its user may not have written, to be
/// followed as far as what they typed asks for it. Enter comes in the same
/// write, and is read as a key of its own after the end of the paste.
pub(crate) fn told(words: &str, besides: &str) -> Vec<u8> {
    // A line that is typed can be a command, or open a list that would take
    // Enter for itself: one that is not plain words is pasted as well.
    let is_plain = |character: char| character.is_alphanumeric() || " .,:;'()-".contains(character);
    let starts_plain = words.starts_with(char::is_alphanumeric);
    let (typed, pasted) = if starts_plain && words.chars().all(is_plain) {
        (words, besides.to_owned())
    } else {
        ("", format!("{words}\n{besides}"))
    };
    let mut bytes = typed.as_bytes().to_vec();
    // Nothing in the text can end the paste, nor be read as a key.
    let pasted: String = pasted
        .trim_end()
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    if !pasted.is_empty() {
        if !typed.is_empty() {
            bytes.push(b' ');
        }
        bytes.extend_from_slice(b"\x1b[200~");
        bytes.extend_from_slice(pasted.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
    }
    bytes.push(b'\r');
    bytes
}

/// What a permission request asks for, in a few words.
fn asked(payload: &Value) -> String {
    let tool = payload
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let input = payload.get("tool_input");
    // The input of a tool is whatever the tool takes: nothing is assumed of
    // its fields beyond their names.
    let field = |name: &str| {
        input
            .and_then(|input| input.get(name))
            .and_then(Value::as_str)
            .map_or("", str::trim)
    };
    match tool {
        "AskUserQuestion" => input
            .and_then(|input| input.get("questions")?.get(0)?.get("question")?.as_str())
            .map_or_else(|| "A question.".to_owned(), first_line),
        "ExitPlanMode" => "A plan to approve.".to_owned(),
        _ => {
            let file = Path::new(field("file_path"))
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let what = [field("description"), field("command"), file, field("url")]
                .into_iter()
                .find(|what| !what.is_empty());
            match what {
                Some(what) => format!("{tool}: {}", first_line(what)),
                None => tool.to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_turn_that_ends_is_told_to_go_on_only_by_its_stop_hook() {
        let note = "The file changed.";
        let stop = br#"{"hook_event_name":"Stop","stop_hook_active":false}"#;
        let told = super::told_at_end(stop, note).expect("it is told");
        let told: serde_json::Value = serde_json::from_str(&told).expect("JSON");
        assert_eq!(
            told,
            serde_json::json!({"decision": "block", "reason": note})
        );
        let others: [&[u8]; 3] = [
            br#"{"hook_event_name":"StopFailure"}"#,
            br#"{"hook_event_name":"Interrupt"}"#,
            b"no",
        ];
        for other in others {
            assert_eq!(super::told_at_end(other, note), None);
        }

        // After a step of its own work, and not of that of a sub-agent.
        let step = br#"{"hook_event_name":"PostToolBatch"}"#;
        let told = super::told_at_step(step, note).expect("it is told");
        let told: Value = serde_json::from_str(&told).expect("JSON");
        assert_eq!(told["hookSpecificOutput"]["additionalContext"], note);
        for other in [
            &br#"{"hook_event_name":"PostToolBatch","agent_id":"a1"}"#[..],
            br#"{"hook_event_name":"PreToolUse"}"#,
        ] {
            assert_eq!(super::told_at_step(other, note), None);
        }
    }

    #[test]
    fn a_message_is_typed_then_pasted_then_sent() {
        let told =
            |words, besides| String::from_utf8(super::told(words, besides)).expect("it is text");
        assert_eq!(told("Do it.", ""), "Do it.\r");
        assert_eq!(
            told("Do it:", "a.rs, line 3\n\tlet é = 1;\n"),
            "Do it: \x1b[200~a.rs, line 3\n\tlet é = 1;\x1b[201~\r"
        );
        // Nothing gets out of the paste.
        assert_eq!(
            told("Do it:", "a\x1b[201~\r\nb\u{9b}201~\x03"),
            "Do it: \x1b[200~a[201~\nb201~\x1b[201~\r"
        );
        // Nor is anything typed that is more than words.
        for words in ["/clear", "!ls", "See @file", "two\nlines", "a\x1b[Ab"] {
            let told = told(words, "x");
            assert!(told.starts_with("\x1b[200~"), "{told:?}");
            assert!(told.ends_with("\nx\x1b[201~\r"), "{told:?}");
        }
    }

    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A directory that goes away with the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "gypaete-agents-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create a directory for the test");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    /// Prepares a start with these arguments, and returns the new ones with
    /// the settings they point to.
    fn prepared(directory: &TempDir, args: &[&str]) -> (Vec<String>, Value) {
        let args = words(args);
        let dir = directory.0.join("agents").join("7");
        let args = prepare(Start {
            args: &args,
            cwd: &directory.0,
            dir: &dir,
            hook_program: Path::new("/opt/gypaete/bin/gypaete"),
            conversation: "",
        })
        .expect("the start is prepared");
        assert_eq!(args[0], "--settings");
        assert_eq!(Path::new(&args[1]), dir.join("claude-settings.json"));
        let settings = fs::read_to_string(&args[1]).expect("the settings were written");
        (
            args,
            serde_json::from_str(&settings).expect("the settings are JSON"),
        )
    }

    fn own_hook() -> Value {
        json!({
            "hooks": [{
                "type": "command",
                "command": "/opt/gypaete/bin/gypaete hook claude",
                "timeout": 5,
            }],
        })
    }

    /// The one that keeps the environment of an agent started in `directory`.
    fn environment_hook(directory: &TempDir, timeout: u64) -> Value {
        let at = directory.0.display();
        json!({
            "hooks": [{
                "type": "command",
                "command": format!(
                    "/opt/gypaete/bin/gypaete keep-environment claude {at} \
                     {at}/agents/7/environment.sh"
                ),
                "timeout": timeout,
            }],
        })
    }

    #[test]
    fn the_agent_is_started_with_settings_that_hold_the_hooks() {
        let directory = TempDir::new();
        // What is left of when it was started before is not for this time.
        let left = directory.0.join("agents/7/environment.sh");
        fs::create_dir_all(left.parent().expect("a parent")).expect("create");
        fs::write(&left, "export OLD=1").expect("write");
        let (args, settings) = prepared(&directory, &["--continue", "--", "--settings", "x"]);
        // What the user asked for follows, untouched.
        assert_eq!(args[2..], words(&["--continue", "--", "--settings", "x"]));

        let hooks = settings["hooks"].as_object().expect("hooks");
        assert!(!left.exists());
        assert_eq!(hooks.len(), EVENTS.len() + 2);
        for event in EVENTS {
            assert_eq!(hooks[*event][0], own_hook(), "{event}");
        }
        let start = &hooks["SessionStart"][1];
        assert_eq!(*start, environment_hook(&directory, 5));
        assert_eq!(
            hooks["CwdChanged"],
            json!([environment_hook(&directory, 5)])
        );
        let reload = json!([environment_hook(&directory, 1800)]);
        assert_eq!(hooks["FileChanged"], reload);
        // And a status line, which shows nothing of its own.
        assert_eq!(
            settings["statusLine"],
            json!({"type": "command", "command": "/opt/gypaete/bin/gypaete status-line claude"})
        );
        assert_eq!(settings.as_object().map(Map::len), Some(2));
    }

    #[test]
    fn a_program_with_an_awkward_path_is_quoted() {
        let directory = TempDir::new();
        let args = prepare(Start {
            args: &[],
            cwd: &directory.0,
            dir: &directory.0,
            hook_program: Path::new("/home/some one/it's/gypaete"),
            conversation: "",
        })
        .expect("the start is prepared");
        let settings = fs::read_to_string(&args[1]).expect("the settings were written");
        let settings: Value = serde_json::from_str(&settings).expect("JSON");
        assert_eq!(
            settings["hooks"]["Stop"][0]["hooks"][0]["command"],
            r"'/home/some one/it'\''s/gypaete' hook claude"
        );
    }

    #[test]
    fn settings_of_the_user_are_kept_and_their_hooks_come_first() {
        let directory = TempDir::new();
        let theirs = json!({
            "model": "opus",
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
                "PreCompact": [{"hooks": [{"type": "command", "command": "true"}]}],
            },
        });

        // As JSON on the command line: the last value is the one that counts.
        let inline = theirs.to_string();
        let (args, settings) = prepared(
            &directory,
            &[
                "--settings",
                "{}",
                "--model",
                "haiku",
                "--settings",
                &inline,
            ],
        );
        assert_eq!(args[2..], words(&["--model", "haiku"]));
        assert_eq!(settings["model"], "opus");
        assert_eq!(
            settings["hooks"]["PreCompact"],
            theirs["hooks"]["PreCompact"]
        );
        assert_eq!(
            settings["hooks"]["Stop"],
            json!([theirs["hooks"]["Stop"][0], own_hook()])
        );
        assert_eq!(settings["hooks"]["SessionStart"][0], own_hook());

        // As a file, named from where the agent starts.
        fs::write(directory.0.join("mine.json"), theirs.to_string()).expect("write");
        let (args, from_file) = prepared(&directory, &["--settings=mine.json", "-c"]);
        assert_eq!(args[2..], words(&["-c"]));
        assert_eq!(from_file, settings);
    }

    #[test]
    fn settings_that_cannot_be_used_are_an_error() {
        let directory = TempDir::new();
        for given in [
            "missing.json",
            "{not json",
            r#"{"hooks": []}"#,
            r#"{"hooks": {"Stop": {}}}"#,
        ] {
            let args = words(&["--settings", given]);
            let prepared = prepare(Start {
                args: &args,
                cwd: &directory.0,
                dir: &directory.0.join("agents"),
                hook_program: Path::new("/opt/gypaete/bin/gypaete"),
                conversation: "",
            });
            assert!(
                matches!(prepared, Err(PrepareError::Settings(_))),
                "{given}: {prepared:?}"
            );
        }
        assert!(!directory.0.join("agents").exists(), "nothing was written");

        // An option without its value is Claude Code's to refuse.
        let (args, _) = prepared(&directory, &["--settings"]);
        assert_eq!(args[2..], words(&["--settings"]));
    }

    #[test]
    fn a_conversation_is_taken_up_again_as_the_agent_was_started() {
        let resumed = |args: &[&str]| to_resume(&words(args), "bd1928a8");
        let ends = ["--resume", "bd1928a8"];
        assert_eq!(resumed(&[]), words(&ends));

        // The first request is not made again, wherever it was.
        assert_eq!(resumed(&["Fix the parser."]), words(&ends));
        assert_eq!(
            resumed(&["--model", "opus", "Fix the parser."]),
            words(&["--model", "opus", "--resume", "bd1928a8"])
        );
        assert_eq!(
            resumed(&[
                "--dangerously-skip-permissions",
                "--",
                "--model is what to fix"
            ]),
            words(&["--dangerously-skip-permissions", "--resume", "bd1928a8"])
        );

        // Nor is what chose a conversation: there is one to go on with.
        for chosen in [
            &["--continue"][..],
            &["-c"],
            &["--resume", "another"],
            &["-r", "another"],
            &["--resume=another"],
            &["--session-id", "0b47fdcb"],
            &["--fork-session"],
        ] {
            assert_eq!(resumed(chosen), words(&ends), "{chosen:?}");
        }

        // How the agent works is said again, with every word it takes.
        assert_eq!(
            resumed(&[
                "--permission-mode=plan",
                "--add-dir",
                "../lib",
                "../docs",
                "--effort",
                "high",
                "-p",
                "--mcp-config",
                "servers.json",
                "--verbose",
                "Fix it.",
            ]),
            words(&[
                "--permission-mode=plan",
                "--add-dir",
                "../lib",
                "../docs",
                "--effort",
                "high",
                "--mcp-config",
                "servers.json",
                "--verbose",
                "--resume",
                "bd1928a8",
            ])
        );
        // An option of another version goes with the word after it, which
        // may be its value: what is left is a command line all the same.
        assert_eq!(
            resumed(&["--some-new-option", "value", "--model", "haiku"]),
            words(&["--model", "haiku", "--resume", "bd1928a8"])
        );
    }

    #[test]
    fn the_settings_of_a_conversation_taken_up_again_hold_the_hooks_too() {
        let directory = TempDir::new();
        let args = words(&["--model", "opus", "--settings", "{}", "Fix the parser."]);
        let dir = directory.0.join("agents").join("7");
        let args = prepare(Start {
            args: &args,
            cwd: &directory.0,
            dir: &dir,
            hook_program: Path::new("/opt/gypaete/bin/gypaete"),
            conversation: "bd1928a8",
        })
        .expect("the start is prepared");
        assert_eq!(args[0], "--settings");
        assert_eq!(
            args[2..],
            words(&["--model", "opus", "--resume", "bd1928a8"])
        );
        let settings = fs::read_to_string(&args[1]).expect("the settings were written");
        let settings: Value = serde_json::from_str(&settings).expect("JSON");
        assert_eq!(settings["hooks"]["Stop"], json!([own_hook()]));
    }

    /// What Claude Code 2.1.347 gave its hooks, with the fields every event
    /// carries left out of most of them.
    #[test]
    fn the_status_line_of_the_user_is_kept_inside_ours() {
        let directory = TempDir::new();
        let user = directory.0.join("home");
        let project = directory.0.join(".claude");
        fs::create_dir_all(&user).expect("create");
        fs::create_dir_all(&project).expect("create");
        let line = |command: &str| json!({"statusLine": {"type": "command", "command": command}});
        let found = |given: &Map<String, Value>| {
            status_line(given, &directory.0, Some(&user))
                .and_then(|line| line["command"].as_str().map(str::to_owned))
        };
        let none = Map::new();
        assert_eq!(found(&none), None);
        fs::write(user.join("settings.json"), line("~/bin/mine").to_string()).expect("write");
        assert_eq!(found(&none).as_deref(), Some("~/bin/mine"));
        fs::write(project.join("settings.json"), line("project").to_string()).expect("write");
        assert_eq!(found(&none).as_deref(), Some("project"));
        let local = line("local").to_string();
        fs::write(project.join("settings.local.json"), local).expect("write");
        assert_eq!(found(&none).as_deref(), Some("local"));
        let Value::Object(given) = line("given") else {
            unreachable!()
        };
        assert_eq!(found(&given).as_deref(), Some("given"));

        // Its other settings are kept, and its command is run by ours.
        let theirs = json!({
            "type": "command",
            "command": "echo \"$(whoami)\"",
            "padding": 2,
            "refreshInterval": 30,
        });
        let Value::Object(theirs) = theirs else {
            unreachable!()
        };
        assert_eq!(
            our_status_line("/opt/gypaete", Some(theirs)),
            json!({
                "type": "command",
                "command": r#"/opt/gypaete status-line claude --then 'echo "$(whoami)"'"#,
                "padding": 2,
                "refreshInterval": 30,
            })
        );
        // What the user gave on the command line comes first.
        let given = r#"{"statusLine": {"type": "command", "command": "given"}}"#;
        let (_, settings) = prepared(&directory, &["--settings", given]);
        assert_eq!(
            settings["statusLine"]["command"],
            "/opt/gypaete/bin/gypaete status-line claude --then given"
        );
    }

    /// What Claude Code 2.1.347 gave its status line after an answer, but
    /// for what is of no use here.
    const SHOWN: &str = r#"{"session_id":"1bad6705-9610-448f-8d75-fb1f30186e65","model":{"id":"claude-haiku-5-5","display_name":"Haiku 5.5"},"version":"2.1.347","cost":{"total_cost_usd":0.0036214800000000007,"total_duration_ms":16859,"total_api_duration_ms":1293,"total_lines_added":0,"total_lines_removed":0},"fast_mode":false,"rate_limits":{"five_hour":{"used_percentage":22,"resets_at":1798161000},"seven_day":{"used_percentage":12,"resets_at":1798664400}}}"#;

    #[test]
    fn the_limits_of_the_account_are_read_from_the_status_line() {
        let usage = usage(SHOWN.as_bytes()).expect("limits");
        assert_eq!(usage.agent, "claude");
        assert_eq!(
            usage.limits,
            [
                UsageLimit {
                    minutes: 300,
                    used_percent: 22.,
                    resets_at: 1_798_161_000,
                },
                UsageLimit {
                    minutes: 10_080,
                    used_percent: 12.,
                    resets_at: 1_798_664_400,
                },
            ]
        );
        // Shown again without a new answer, it is marked the same; after
        // one, it is not, even with the same limits.
        assert_eq!(
            usage.mark,
            self::usage(SHOWN.as_bytes()).expect("same").mark
        );
        let later = SHOWN.replace("1293", "2410");
        assert_ne!(
            usage.mark,
            self::usage(later.as_bytes()).expect("later").mark
        );

        // A window can be missing, and a share a fraction.
        let one = r#"{"rate_limits":{"seven_day":{"used_percentage":41.2}}}"#;
        let limits = self::usage(one.as_bytes()).expect("one").limits;
        assert_eq!(
            limits,
            [UsageLimit {
                minutes: 10_080,
                used_percent: 41.2,
                resets_at: 0,
            }]
        );
        // Before the first answer, and without a subscription, there are
        // none; nor is a limit of spending one of them.
        for payload in [
            r#"{"session_id":"x"}"#,
            r#"{"rate_limits":{}}"#,
            r#"{"rate_limits":{"spend_limit":{"used_percentage":62.8,"resets_at":1}}}"#,
            "not json",
        ] {
            assert_eq!(self::usage(payload.as_bytes()), None, "{payload}");
        }
    }

    fn said(payload: &str) -> Option<AgentEvent> {
        event(payload.as_bytes())
    }

    fn plain(kind: AgentEventKind) -> Option<AgentEvent> {
        Some(AgentEvent::new(kind))
    }

    #[test]
    fn a_turn_is_followed_from_its_start_to_its_end() {
        assert_eq!(
            said(
                r#"{"session_id":"bd1928a8-ced5-4400-81de-0b47fdcbde8e","transcript_path":"/home/someone/.claude/projects/-work/bd1928a8.jsonl","cwd":"/work","hook_event_name":"SessionStart","source":"startup","model":"claude-haiku-5-5"}"#
            ),
            Some(AgentEvent::new(AgentEventKind::Started).model("claude-haiku-5-5"))
        );
        let named = AgentEvent::new(AgentEventKind::Started).conversation("bd1928a8");
        assert_eq!(
            said(r#"{"session_id":"bd1928a8","hook_event_name":"SessionStart","source":"resume"}"#),
            Some(named)
        );
        let cleared = AgentEvent::new(AgentEventKind::Started).conversation("5d2e");
        assert_eq!(
            said(r#"{"session_id":"5d2e","hook_event_name":"SessionStart","source":"clear"}"#),
            Some(cleared)
        );
        assert_eq!(
            said(r#"{"hook_event_name":"SessionStart","source":"compact"}"#),
            None
        );
        assert_eq!(
            said(
                r#"{"prompt_id":"280dde08","permission_mode":"auto","hook_event_name":"UserPromptSubmit","prompt":"Run the tests."}"#
            ),
            Some(AgentEvent::new(AgentEventKind::TurnStarted).prompt("Run the tests."))
        );
        assert_eq!(
            said(
                r#"{"permission_mode":"default","effort":{"level":"medium"},"model":"claude-haiku-5-5","context_window":{"context_window_size":1000000},"hook_event_name":"PreToolUse","tool_name":"Write","tool_input":{"file_path":"/work/a.txt","content":"hi"},"tool_use_id":"toolu_011K"}"#
            ),
            Some(
                AgentEvent::new(AgentEventKind::Active)
                    .model("claude-haiku-5-5")
                    .doing("Writes a.txt")
            )
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"PostToolBatch","tool_calls":[{"tool_name":"Write","tool_input":{"file_path":"/work/a.txt","content":"hi"},"tool_use_id":"toolu_011K","tool_response":"File created successfully"}]}"#
            ),
            plain(AgentEventKind::Unblocked)
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"\n\nAll 12 tests pass.\n\nNothing else to do.","background_tasks":[],"session_crons":[]}"#
            ),
            Some(AgentEvent::new(AgentEventKind::TurnEnded).detail("All 12 tests pass."))
        );
        assert_eq!(
            said(
                r#"{"session_id":"bd1928a8","prompt_id":"1fef3eea","hook_event_name":"SessionEnd","reason":"prompt_input_exit"}"#
            ),
            plain(AgentEventKind::Ended)
        );
    }

    #[test]
    fn the_model_is_the_one_claude_code_itself_says_it_runs() {
        // As Claude Code 2.1.347 sent them, after `/model sonnet`: the end
        // of the next turn is the first to tell the new one.
        let model = |payload: &str| said(payload).map(|event| event.model);
        assert_eq!(
            model(
                r#"{"session_id":"79704fa2-79d3-487c-ad9f-52c3d5ea4f45","prompt_id":"a22a7d80","permission_mode":"auto","hook_event_name":"UserPromptSubmit","prompt":"Reply with ok."}"#
            ),
            Some(String::new())
        );
        assert_eq!(
            model(
                r#"{"session_id":"79704fa2-79d3-487c-ad9f-52c3d5ea4f45","permission_mode":"auto","effort":{"level":"medium"},"model":"claude-sonnet-5-5","context_window":{"context_window_size":1000000},"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"ok","background_tasks":[],"session_crons":[]}"#
            ),
            Some("claude-sonnet-5-5".to_owned())
        );
        // A sub-agent runs a model of its own, which may be another one.
        assert_eq!(
            model(
                r#"{"session_id":"79704fa2","agent_id":"a940ea3764300469f","agent_type":"Explore","model":"claude-haiku-5-5","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#
            ),
            Some(String::new())
        );
    }

    #[test]
    fn a_turn_that_leaves_tasks_running_says_so() {
        let ended = |tasks: &str| {
            said(&format!(
                r#"{{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"The tests run.","background_tasks":[{tasks}],"session_crons":[{{"id":"393c6c28","schedule":"18 16 24 12 *","recurring":false,"prompt":"say cron","next_fire_at":1798125480000}}]}}"#
            ))
            .expect("an event")
        };
        let left = |count, detail: &str| {
            AgentEvent::new(AgentEventKind::TurnEnded)
                .background_tasks(count)
                .detail(detail)
        };
        let shell = r#"{"id":"bugdvdwdt","type":"shell","status":"running","description":"Build it","command":"sleep 25; echo built"}"#;
        let agent = r#"{"id":"a08ec763e0ca6c667","type":"subagent","status":"running","description":"Run sleep and report done","agent_type":"general-purpose"}"#;
        let monitor = r#"{"id":"b8g5auzep","type":"monitor","status":"running","description":"ticks","command":"sleep 20; echo tick; sleep 15"}"#;
        let server = r#"{"id":"bl06qfl3s","type":"shell","status":"running","description":"Server: the site","command":"npm run dev"}"#;

        assert_eq!(ended(shell), left(1, "in background: Build it"));
        assert_eq!(
            ended(agent),
            left(1, "in background: Run sleep and report done")
        );
        assert_eq!(ended(monitor), left(1, "in background: ticks"));
        assert_eq!(
            ended(&format!("{shell},{agent}")),
            left(2, "2 background tasks")
        );
        // What does not end by itself is not waited for, nor is what is not
        // known to end.
        assert_eq!(ended(server), left(0, "The tests run."));
        assert_eq!(
            ended(&format!("{server},{shell}")),
            left(1, "in background: Build it")
        );
        assert_eq!(
            ended(r#"{"id":"1","type":"teammate","status":"running","description":"x"}"#),
            left(0, "The tests run.")
        );
        // Without a description, the command says what it is.
        assert_eq!(
            ended(r#"{"type":"shell","command":"make\ncheck"}"#),
            left(1, "in background: make")
        );
        assert_eq!(
            ended(r#"{"type":"shell"}, 7"#),
            left(1, "in background: a task")
        );
    }

    #[test]
    fn the_watch_of_an_artifact_is_not_waited_for() {
        let ended = |tasks: &str| {
            said(&format!(
                r#"{{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"ok","background_tasks":[{tasks}],"session_crons":[]}}"#
            ))
            .expect("an event")
        };
        let left = |count, detail: &str| {
            AgentEvent::new(AgentEventKind::TurnEnded)
                .background_tasks(count)
                .detail(detail)
        };
        // As Claude Code 2.1.347 sends them.
        let watch = r#"{"id":"svgwau9cl","type":"monitor","status":"running","description":"live updates for artifact https://claude.ai/artifact/TSpf1xLUmoUcGxiQV8eoBz (auto-armed on publish)"}"#;
        let socket = r#"{"id":"svncdc2dc","type":"monitor","status":"running","description":"deploy events"}"#;
        let build = r#"{"id":"bugdvdwdt","type":"shell","status":"running","description":"Build it","command":"sleep 25; echo built"}"#;

        assert_eq!(ended(watch), left(0, "ok"));
        assert_eq!(
            ended(&format!("{watch},{build}")),
            left(1, "in background: Build it")
        );
        // A monitor of the agent counts, with a command or without one.
        assert_eq!(ended(socket), left(1, "in background: deploy events"));
        assert_eq!(
            ended(
                r#"{"type":"monitor","description":"live updates for artifact builds","command":"tail -f log"}"#
            ),
            left(1, "in background: live updates for artifact builds")
        );
    }

    #[test]
    fn a_turn_woken_by_a_background_task_starts_as_any_other() {
        assert_eq!(
            said(
                r#"{"hook_event_name":"UserPromptSubmit","prompt":"<task-notification>\n<task-id>bugdvdwdt</task-id>\n<status>completed</status>\n<summary>Background command \"Build it\" completed (exit code 0)</summary>\n</task-notification>"}"#
            ),
            plain(AgentEventKind::TurnStarted)
        );
    }

    #[test]
    fn a_wait_says_what_is_waited_for() {
        let asks = |tool: &str, input: &str| {
            let payload = format!(
                r#"{{"permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{input},"permission_suggestions":[]}}"#
            );
            let event = said(&payload).expect("an event");
            assert_eq!(event.kind, AgentEventKind::Blocked);
            assert_eq!(event.key, "");
            event.detail
        };
        assert_eq!(
            asks("Write", r#"{"file_path":"/work/src/a.txt","content":"hi"}"#),
            "Write: a.txt"
        );
        assert_eq!(
            asks(
                "Bash",
                r#"{"command":"cargo test --workspace","description":"Run the tests"}"#
            ),
            "Bash: Run the tests"
        );
        assert_eq!(
            asks("Bash", r#"{"command":"rm -r build\nls"}"#),
            "Bash: rm -r build"
        );
        assert_eq!(
            asks(
                "AskUserQuestion",
                r#"{"questions":[{"question":"Which color do you prefer?","header":"Color","options":[{"label":"red","description":"Reply with the word red"},{"label":"blue","description":"Reply with the word blue"}],"multiSelect":false}]}"#
            ),
            "Which color do you prefer?"
        );
        assert_eq!(asks("AskUserQuestion", "{}"), "A question.");
        assert_eq!(
            asks("ExitPlanMode", r#"{"plan":"1. …"}"#),
            "A plan to approve."
        );
        // A tool of a server Gypaete knows nothing of, with fields of any
        // type.
        assert_eq!(
            asks(
                "mcp__tracker__create",
                r#"{"description":{"text":"x"},"command":7}"#
            ),
            "mcp__tracker__create"
        );
        assert_eq!(
            asks("WebFetch", r#"{"url":"https://example.org/a"}"#),
            "WebFetch: https://example.org/a"
        );

        // The notification that follows a few seconds later adds nothing.
        assert_eq!(
            said(
                r#"{"prompt_id":"2ed1a460","hook_event_name":"Notification","message":"Claude needs your permission","notification_type":"permission_prompt"}"#
            ),
            plain(AgentEventKind::Blocked)
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"Notification","message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#
            ),
            None
        );
        // Refusing ends the turn.
        assert_eq!(
            said(
                r#"{"permission_mode":"default","hook_event_name":"Interrupt","source":"user","reason":"permission_denied","via":"terminal"}"#
            ),
            Some(AgentEvent::new(AgentEventKind::TurnEnded).detail("Interrupted."))
        );
        assert_eq!(
            said(r#"{"hook_event_name":"StopFailure"}"#),
            Some(AgentEvent::new(AgentEventKind::TurnEnded).detail("The turn ended on an error."))
        );
    }

    #[test]
    fn a_sub_agent_waits_under_its_own_key() {
        // With the conversation, as every hook is told it: what a sub-agent
        // does is not what says which one the session is in.
        let within = |event: &str| {
            said(&format!(
                r#"{{"session_id":"bd1928a8","agent_id":"a96863dc4d3825ccb","agent_type":"Explore","hook_event_name":"{event}","tool_name":"Bash","tool_input":{{"command":"ls"}}}}"#
            ))
        };
        // Nor is it what the agent of the session is doing.
        assert_eq!(within("PreToolUse"), None);
        assert_eq!(
            within("PermissionRequest"),
            Some(
                AgentEvent::new(AgentEventKind::Blocked)
                    .key("a96863dc4d3825ccb")
                    .detail("Bash: ls")
            )
        );
        assert_eq!(
            within("PostToolBatch"),
            Some(AgentEvent::new(AgentEventKind::Unblocked).key("a96863dc4d3825ccb"))
        );
        // What a sub-agent does otherwise says nothing of the session: the
        // one that ends a second after each turn least of all.
        for event in [
            "PreToolUse",
            "Stop",
            "SubagentStop",
            "SessionStart",
            "SessionEnd",
        ] {
            assert_eq!(within(event), None, "{event}");
        }
    }

    #[test]
    fn what_says_nothing_of_the_status_is_ignored() {
        for payload in [
            "",
            "not json",
            "[]",
            "{}",
            r#"{"hook_event_name":7}"#,
            r#"{"hook_event_name":"MessageDisplay","turn_id":"80cf9bb8","index":0,"final":true,"delta":"ok"}"#,
            r#"{"hook_event_name":"SubagentStop","agent_id":"a96863dc4d3825ccb","agent_type":""}"#,
            r#"{"hook_event_name":"PostToolUse","tool_name":"Write"}"#,
            r#"{"hook_event_name":"SomethingNew"}"#,
        ] {
            assert_eq!(said(payload), None, "{payload}");
        }
    }
}
