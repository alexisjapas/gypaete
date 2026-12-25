//! Codex.
//!
//! Codex runs hooks given in its configuration, and takes more of it on its
//! command line: `-c <key>=<value>`. Hooks given that way are added to those
//! of the user and of the project, so nothing is written to a file of
//! theirs. Each hook receives one JSON object on its standard input, and
//! inherits the environment Codex was started with.
//!
//! Codex runs a hook only once the user has trusted it, which it remembers
//! as a digest of what the hook is. It reads such digests from its command
//! line too: Gypaete gives it those of its own hooks, and of nothing else.
//! A hook of the user or of a project is still theirs to review. Should a
//! later version compute the digest in another way, Codex would ask the
//! user to review these hooks instead of running them.
//!
//! Codex names each conversation, tells that name to every hook, and takes
//! it on its command line to go on with one: `resume <name>`.
//!
//! What is relied on here was observed with Codex 0.177.4, against a
//! stand-in for its model; the tests hold what it sent, and its options are
//! those its `--help` listed.

use std::path::{Path, PathBuf};

use gypaete_proto::{AgentEvent, AgentEventKind, AgentModel};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::options::{Takes, kept};
use crate::{Agent, PrepareError, Start, first_line, shell_word};

/// The option that gives Codex one more value of its configuration.
const CONFIG_OPTION: &str = "-c";

/// What its configuration calls the effort of the model: it has no option of
/// its own, and the help of `codex exec` names this one.
pub(crate) const EFFORT_KEY: &str = "model_reasoning_effort";

/// Where Codex keeps the models its account has, in its own directory.
const MODELS_FILE: &str = "models_cache.json";

/// The command that makes Codex go on with a conversation.
const RESUME_COMMAND: &str = "resume";

/// How long Codex waits for one hook, in seconds. A hook answers in a few
/// milliseconds; this is for a daemon that does not answer at all.
const HOOK_TIMEOUT_SECONDS: u64 = 5;

/// The most Codex waits for the hook of an interruption: it warns the user
/// about one that asks for more.
const INTERRUPT_TIMEOUT_SECONDS: u64 = 3;

/// The file Codex says a hook of its command line comes from, in the name
/// it gives the hook.
const COMMAND_LINE: &str = "/<session-flags>/config.toml";

/// An event a hook is installed for.
struct Hooked {
    /// What the configuration calls it.
    event: &'static str,
    /// What it is called where trust is kept.
    key: &'static str,
    timeout: u64,
}

const fn hooked(event: &'static str, key: &'static str) -> Hooked {
    Hooked {
        event,
        key,
        timeout: HOOK_TIMEOUT_SECONDS,
    }
}

/// `PreToolUse`, `PostToolUse` and `PostModelRequest` are the frequent
/// ones: once per tool call, and once per answer of the model.
///
/// `SessionEnd` is not here. It is sent for each conversation that was
/// opened, the ones that `/new` left behind included and possibly long
/// after: it does not say that the agent is gone, which the end of its
/// program does.
const EVENTS: &[Hooked] = &[
    hooked("SessionStart", "session_start"),
    hooked("UserPromptSubmit", "user_prompt_submit"),
    hooked("PreToolUse", "pre_tool_use"),
    hooked("PermissionRequest", "permission_request"),
    hooked("PostToolUse", "post_tool_use"),
    hooked("PostModelRequest", "post_model_request"),
    hooked("SubagentStop", "subagent_stop"),
    hooked("Stop", "stop"),
    Hooked {
        event: "Interrupt",
        key: "interrupt",
        timeout: INTERRUPT_TIMEOUT_SECONDS,
    },
];

/// The options a conversation that is taken up again is given anew, among
/// those it was first started with: those that say how the agent works.
/// Whatever is not here is left out ([`kept`]): `--worktree` and `--cloud`
/// would start somewhere else, and `--image` goes with the first request.
const KEPT_OPTIONS: &[(&str, Takes)] = &[
    ("--add-dir", Takes::One),
    ("--approve-for-me", Takes::Nothing),
    ("--ask-for-approval", Takes::One),
    ("-a", Takes::One),
    ("--cd", Takes::One),
    ("-C", Takes::One),
    ("--config", Takes::One),
    ("-c", Takes::One),
    ("--dangerously-bypass-approvals-and-sandbox", Takes::Nothing),
    ("--dangerously-bypass-hook-trust", Takes::Nothing),
    ("--disable", Takes::One),
    ("--enable", Takes::One),
    ("--local-provider", Takes::One),
    ("--model", Takes::One),
    ("-m", Takes::One),
    ("--no-alt-screen", Takes::Nothing),
    ("--no-daemon", Takes::Nothing),
    ("--oss", Takes::Nothing),
    ("--profile", Takes::One),
    ("-p", Takes::One),
    ("--remote", Takes::One),
    ("--remote-auth-token-env", Takes::One),
    ("--sandbox", Takes::One),
    ("-s", Takes::One),
    ("--search", Takes::Nothing),
    ("--strict-config", Takes::Nothing),
];

/// The models Codex would list for its user, the latest of each kind. What
/// it keeps is its own, and can change: what cannot be read lists none.
pub(crate) fn models() -> Vec<AgentModel> {
    let directory = std::env::var_os("CODEX_HOME")
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".codex")));
    directory
        .and_then(|directory| std::fs::read(directory.join(MODELS_FILE)).ok())
        .map(|kept| listed(&kept))
        .unwrap_or_default()
}

/// A model of that file that is to be listed, with what tells how recent it
/// is among those of its kind.
struct Listed {
    model: AgentModel,
    /// The kind and the version its name gives: `gpt-6.2-sol` is the 6.2 of
    /// Sol. Codex has no field for either, and no alias for the latest of a
    /// kind. A name of another shape has none.
    generation: Option<(String, Vec<u64>)>,
    /// The place Codex gives it in its own list, first being the lowest.
    priority: Option<i64>,
}

impl Listed {
    /// Whether `other` replaces it: the same kind, newer by its name, and
    /// ranked earlier by Codex. Where the two disagree, or one does not say,
    /// both stay: nothing is left out on one hint alone.
    fn replaced_by(&self, other: &Self) -> bool {
        match (
            &self.generation,
            &other.generation,
            self.priority,
            other.priority,
        ) {
            (Some((kind, version)), Some((other_kind, newer)), Some(rank), Some(earlier)) => {
                kind == other_kind && newer > version && earlier < rank
            }
            _ => false,
        }
    }
}

/// The kind and the version a name gives: `gpt-<version>-<kind>`, the version
/// being numbers separated by dots.
fn generation(slug: &str) -> Option<(String, Vec<u64>)> {
    let (version, kind) = slug.strip_prefix("gpt-")?.split_once('-')?;
    let version: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    (!kind.is_empty()).then_some((kind.to_owned(), version?))
}

/// The latest of each kind among the models of that file that are to be
/// listed. A model that no other replaces is listed as it is.
fn listed(kept: &[u8]) -> Vec<AgentModel> {
    let kept: Value = serde_json::from_slice(kept).unwrap_or_default();
    let text = |value: &Value, name: &str| {
        let text = value.get(name).and_then(Value::as_str);
        text.unwrap_or_default().to_owned()
    };
    let models = kept.get("models").and_then(Value::as_array);
    let all: Vec<Listed> = models
        .into_iter()
        .flatten()
        .filter(|model| text(model, "visibility") == "list" && !text(model, "slug").is_empty())
        .map(|model| {
            let name = text(model, "slug");
            let label = text(model, "display_name");
            let efforts = model.get("supported_reasoning_levels");
            Listed {
                generation: generation(&name),
                priority: model.get("priority").and_then(Value::as_i64),
                model: AgentModel {
                    label: if label.is_empty() {
                        name.clone()
                    } else {
                        label
                    },
                    name,
                    about: text(model, "description").trim_end_matches('.').to_owned(),
                    efforts: efforts
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|effort| text(effort, "effort"))
                        .filter(|effort| !effort.is_empty())
                        .collect(),
                    usual_effort: text(model, "default_reasoning_level"),
                },
            }
        })
        .collect();
    all.iter()
        .filter(|model| !all.iter().any(|other| model.replaced_by(other)))
        .map(|model| model.model.clone())
        .collect()
}

pub(crate) fn prepare(start: Start<'_>) -> Result<Vec<String>, PrepareError> {
    let program = start
        .hook_program
        .to_str()
        .ok_or_else(|| PrepareError::Path(start.hook_program.to_owned()))?;
    let command = format!("{} hook {}", shell_word(program), Agent::Codex.name());

    // Ahead of what was asked for: options come before a command such as
    // `resume`, and a value the user gives for the same key wins.
    let mut args = Vec::new();
    let mut trusted = Vec::new();
    for hooked in EVENTS {
        args.extend([
            CONFIG_OPTION.to_owned(),
            format!(
                "hooks.{}=[{{hooks=[{{type=\"command\",command={},timeout={}}}]}}]",
                hooked.event,
                toml_string(&command),
                hooked.timeout
            ),
        ]);
        trusted.push(format!(
            "{}={{trusted_hash={}}}",
            toml_string(&format!("{COMMAND_LINE}:{}:0:0", hooked.key)),
            toml_string(&digest(hooked, &command))
        ));
    }
    args.extend([
        CONFIG_OPTION.to_owned(),
        format!("hooks.state={{{}}}", trusted.join(",")),
    ]);

    if start.conversation.is_empty() {
        args.extend(start.args.iter().cloned());
    } else {
        args.extend(kept(start.args, KEPT_OPTIONS));
        args.extend([RESUME_COMMAND.to_owned(), start.conversation.to_owned()]);
    }
    Ok(args)
}

/// `text` as a string of TOML. What JSON escapes, TOML reads the same way.
fn toml_string(text: &str) -> String {
    Value::from(text).to_string()
}

/// The digest by which Codex knows a hook it was told to trust: that of
/// what the hook is, as JSON without spaces whose keys are in order.
fn digest(hooked: &Hooked, command: &str) -> String {
    // Written in order: what a JSON object does with its keys depends on
    // how the crate that holds them was built.
    let identity = json!({
        "event_name": hooked.key,
        "hooks": [{
            "async": false,
            "command": command,
            "timeout": hooked.timeout,
            "type": "command",
        }],
    });
    let digest = Sha256::digest(identity.to_string());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256:{hex}")
}

pub(crate) fn event(payload: &[u8]) -> Option<AgentEvent> {
    let payload: Value = serde_json::from_slice(payload).ok()?;
    let text = |name: &str| payload.get(name).and_then(Value::as_str).unwrap_or("");
    // Empty for Codex itself, and the identifier of the sub-agent for what
    // one of its sub-agents does.
    let agent = text("agent_id");
    let own = agent.is_empty();
    // The conversation is another one after `/new`: the last one told is
    // the one the session is in. A sub-agent is told that of Codex itself,
    // and is not taken to tell.
    let conversation = if own { text("session_id") } else { "" };
    // The model: Codex tells it to every hook, and that of the request
    // that follows `/model` already tells the one it chose. A sub-agent
    // tells its own, which may be another one.
    let model = if own { text("model") } else { "" };
    let event = |kind| {
        AgentEvent::new(kind)
            .key(agent)
            .conversation(conversation)
            .model(model)
    };

    Some(match text("hook_event_name") {
        // Sent with the first request, not when Codex starts. After a
        // compaction the session is where it was.
        "SessionStart" if own && text("source") != "compact" => event(AgentEventKind::Started),
        "UserPromptSubmit" if own => event(AgentEventKind::TurnStarted),
        // A call that is only reviewed is not run, and no end of it is told.
        "PreToolUse" if payload.get("review_only") == Some(&Value::Bool(true)) => return None,
        // A question to the user is a tool like another, which ends when
        // it is answered.
        "PreToolUse" if text("tool_name") == "request_user_input" => {
            event(AgentEventKind::Blocked).detail(asked(&payload))
        }
        "PreToolUse" if own => event(AgentEventKind::Active),
        // Sent as soon as the dialog is shown.
        "PermissionRequest" => event(AgentEventKind::Blocked).detail(asked(&payload)),
        // The ends of calls made together are told together, once none of
        // them waits any more. A sub-agent that ended waits for nothing.
        "PostToolUse" | "SubagentStop" => event(AgentEventKind::Unblocked),
        // The model did not answer, and Codex gave up on it: nothing else
        // is sent for a turn that ends that way.
        "PostModelRequest" if own && text("kind") == "sampling" && text("status") == "failed" => {
            event(AgentEventKind::TurnEnded).detail(failure(text("error")))
        }
        "Stop" if own => {
            event(AgentEventKind::TurnEnded).detail(first_line(text("last_assistant_message")))
        }
        // The user stopped the turn, or refused a permission.
        "Interrupt" if own => event(AgentEventKind::TurnEnded).detail("Interrupted."),
        _ => return None,
    })
}

/// What a tool that waits for the user asks for, in a few words.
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
    let what = match tool {
        "request_user_input" => {
            return input
                .and_then(|input| input.get("questions")?.get(0)?.get("question")?.as_str())
                .map_or_else(|| "A question.".to_owned(), first_line);
        }
        "apply_patch" => patched(field("command")),
        // Why Codex asks, when it says so, and otherwise what it would run.
        _ => [field("description"), field("command")]
            .into_iter()
            .find(|what| !what.is_empty())
            .unwrap_or(""),
    };
    if what.is_empty() {
        tool.to_owned()
    } else {
        format!("{tool}: {}", first_line(what))
    }
}

/// The name of the first file a patch changes.
fn patched(patch: &str) -> &str {
    patch
        .lines()
        .find_map(|line| {
            ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                .into_iter()
                .find_map(|change| line.strip_prefix(change))
        })
        .and_then(|file| Path::new(file.trim()).file_name()?.to_str())
        .unwrap_or("")
}

/// Why the model did not answer: a sentence, or the JSON its service sent.
fn failure(error: &str) -> String {
    let sent: Option<Value> = serde_json::from_str(error).ok();
    let message = sent
        .as_ref()
        .and_then(|sent| sent.get("error")?.get("message")?.as_str())
        .unwrap_or(error);
    match first_line(message) {
        line if line.is_empty() => "The turn ended on an error.".to_owned(),
        line => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_to_choose_from_are_those_codex_lists() {
        // As Codex 0.177.4 keeps them, without what is not read.
        let kept = br#"{"client_version":"0.177.4","models":[
            {"slug":"gpt-reserve","display_name":"GPT-Reserve","visibility":"hide"},
            {"slug":"gpt-6-luna","display_name":"GPT-6-Luna",
             "description":"Fast and affordable model for easier tasks.",
             "default_reasoning_level":"medium","visibility":"list",
             "supported_reasoning_levels":[
                {"effort":"low","description":"Fast"},{"effort":"medium"}]}]}"#;
        assert_eq!(
            listed(kept),
            [AgentModel {
                name: "gpt-6-luna".to_owned(),
                label: "GPT-6-Luna".to_owned(),
                about: "Fast and affordable model for easier tasks".to_owned(),
                efforts: words(&["low", "medium"]),
                usual_effort: "medium".to_owned(),
            }]
        );
        for odd in ["", "[]", r#"{"models":3}"#, r#"{"models":[1,{}]}"#] {
            assert_eq!(listed(odd.as_bytes()), [], "{odd:?}");
        }
    }

    /// The names, as Codex 0.177.4 lists them with `codex debug models`:
    /// slug and priority of each.
    fn catalog(models: &[(&str, i64)]) -> Vec<u8> {
        let models: Vec<Value> = models
            .iter()
            .map(|(slug, priority)| {
                json!({"slug": slug, "display_name": slug, "visibility": "list",
                       "priority": priority})
            })
            .collect();
        json!({"models": models}).to_string().into_bytes()
    }

    fn names(models: Vec<AgentModel>) -> Vec<String> {
        models.into_iter().map(|model| model.name).collect()
    }

    #[test]
    fn only_the_latest_model_of_each_kind_is_listed() {
        let kept = catalog(&[
            ("gpt-6.3-astra", 1),
            ("gpt-6.2-sol", 2),
            ("gpt-6.2-astra", 3),
            ("gpt-6.1-terra", 4),
            ("gpt-6.1-sol", 5),
            ("gpt-6-astra", 6),
            ("gpt-6-sol", 7),
            ("gpt-6-luna", 8),
            ("gpt-5.6-sol", 9),
            ("gpt-5.6-terra", 10),
            ("gpt-5.6-luna", 11),
            ("gpt-5.5", 14),
        ]);
        // A version is compared by its numbers: 6.1 comes after 6 and before
        // 6.10. `gpt-5.5` has no kind, and stays.
        assert_eq!(
            names(listed(&kept)),
            [
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gpt-5.5"
            ]
        );
        let kept = catalog(&[("gpt-6.9-sol", 2), ("gpt-6.10-sol", 1)]);
        assert_eq!(names(listed(&kept)), ["gpt-6.10-sol"]);
    }

    #[test]
    fn a_model_is_kept_unless_its_name_and_its_rank_both_say_it_is_replaced() {
        // Newer by its name, but ranked after: the two disagree.
        let kept = catalog(&[("gpt-6-sol", 1), ("gpt-7-sol", 2)]);
        assert_eq!(names(listed(&kept)), ["gpt-6-sol", "gpt-7-sol"]);
        // The same version, or no rank: nothing says which is the latest.
        let kept = catalog(&[("gpt-6-sol", 1), ("gpt-6-sol-fast", 2), ("gpt-6-terra", 3)]);
        assert_eq!(
            names(listed(&kept)),
            ["gpt-6-sol", "gpt-6-sol-fast", "gpt-6-terra"]
        );
        let kept = br#"{"models":[
            {"slug":"gpt-6-sol","visibility":"list"},
            {"slug":"gpt-7-sol","visibility":"list"}]}"#;
        assert_eq!(names(listed(kept)), ["gpt-6-sol", "gpt-7-sol"]);
        // A name that is not of the shape.
        let kept = catalog(&[
            ("gpt-x-sol", 1),
            ("gpt-6.-sol", 2),
            ("gpt-6-", 3),
            ("gpt-", 4),
        ]);
        assert_eq!(listed(&kept).len(), 4);
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn prepared(program: &str, args: &[&str], conversation: &str) -> Vec<String> {
        prepare(Start {
            args: &words(args),
            cwd: Path::new("/work"),
            dir: Path::new("/nowhere/agents/7"),
            hook_program: Path::new(program),
            conversation,
        })
        .expect("the start is prepared")
    }

    /// How many words are put ahead of what was asked for.
    const AHEAD: usize = 2 * (EVENTS.len() + 1);

    #[test]
    fn the_agent_is_started_with_hooks_it_is_told_to_trust() {
        let args = prepared(
            "/opt/gypaete/bin/gypaete",
            &["--model", "gpt-5.4", "Fix it."],
            "",
        );
        // What the user asked for follows, untouched.
        assert_eq!(args[AHEAD..], words(&["--model", "gpt-5.4", "Fix it."]));

        let (options, values): (Vec<_>, Vec<_>) = args[..AHEAD]
            .chunks(2)
            .map(|pair| (&pair[0], &pair[1]))
            .unzip();
        assert!(options.iter().all(|option| *option == "-c"));
        assert_eq!(
            values[0],
            r#"hooks.SessionStart=[{hooks=[{type="command",command="/opt/gypaete/bin/gypaete hook codex",timeout=5}]}]"#
        );
        assert_eq!(
            values[EVENTS.len() - 1],
            r#"hooks.Interrupt=[{hooks=[{type="command",command="/opt/gypaete/bin/gypaete hook codex",timeout=3}]}]"#
        );
        // Each hook is trusted by its own name, and nothing else is.
        let trust = values[EVENTS.len()];
        assert!(trust.starts_with(
            r#"hooks.state={"/<session-flags>/config.toml:session_start:0:0"={trusted_hash="sha256:"#
        ));
        assert_eq!(trust.matches("trusted_hash").count(), EVENTS.len());
        assert_eq!(trust.matches("/<session-flags>/").count(), EVENTS.len());
        assert!(!args.iter().any(|arg| arg.contains("bypass")));
    }

    #[test]
    fn a_hook_is_trusted_by_the_digest_codex_computes() {
        // What `codex app-server` answered to `hooks/list` for this hook.
        let stop = hooked("Stop", "stop");
        let command = "/opt/gypaete/bin/gypaete hook codex";
        assert_eq!(
            digest(&stop, command),
            "sha256:78099fe107ddb967b0d2db85169184ab3153abdfe591011ad68723a36c2e534a"
        );
    }

    #[test]
    fn a_program_with_an_awkward_path_is_quoted() {
        let args = prepared(r#"/home/some one/a"b/gypaete"#, &[], "");
        assert!(
            args[1].contains(r#"command="'/home/some one/a\"b/gypaete' hook codex","#),
            "{}",
            args[1]
        );
    }

    #[test]
    fn a_conversation_is_taken_up_again_as_the_agent_was_started() {
        let id = "01a2a46c-e09b-71f0-adc4-05af36cc7211";
        let resumed = |args: &[&str]| prepared("/bin/gypaete", args, id)[AHEAD..].to_vec();
        assert_eq!(resumed(&[]), words(&["resume", id]));

        // Neither the first request nor what chose a conversation.
        for left_out in [
            &["Fix the parser."][..],
            &["resume", "another"],
            &["resume", "--last"],
            &["fork", "another", "Go on."],
            &["--image", "a.png", "b.png", "--", "--model is what to fix"],
            &["--worktree"],
            &["--some-new-option", "value"],
        ] {
            assert_eq!(resumed(left_out), words(&["resume", id]), "{left_out:?}");
        }

        // How the agent works is said again, however it was written.
        assert_eq!(
            resumed(&[
                "-m",
                "gpt-5.4",
                "-sread-only",
                "--ask-for-approval=never",
                "-c",
                "model_reasoning_effort=high",
                "--search",
                "Fix it.",
            ]),
            words(&[
                "-m",
                "gpt-5.4",
                "-sread-only",
                "--ask-for-approval=never",
                "-c",
                "model_reasoning_effort=high",
                "--search",
                "resume",
                id,
            ])
        );
    }

    /// What Codex 0.177.4 gave its hooks, with the fields every event
    /// carries left out of most of them.
    fn said(payload: &str) -> Option<AgentEvent> {
        event(payload.as_bytes())
    }

    fn plain(kind: AgentEventKind) -> Option<AgentEvent> {
        Some(AgentEvent::new(kind))
    }

    #[test]
    fn the_model_is_the_one_codex_itself_says_it_runs() {
        // As Codex 0.177.4 sent it, after `/model`: the next request
        // already tells the new one.
        let model = |payload: &str| said(payload).map(|event| event.model);
        assert_eq!(
            model(
                r#"{"session_id":"01a2a46c","turn_id":"01a2a46d","hook_event_name":"UserPromptSubmit","model":"gpt-5.6-luna","permission_mode":"default","prompt":"Reply with ok."}"#
            ),
            Some("gpt-5.6-luna".to_owned())
        );
        // A sub-agent runs a model of its own, which may be another one.
        assert_eq!(
            model(
                r#"{"session_id":"01a2a46c","agent_id":"019b4f0c","agent_type":"explorer","hook_event_name":"PermissionRequest","model":"gpt-6-luna","tool_name":"Bash","tool_input":{"command":"ls"}}"#
            ),
            Some(String::new())
        );
    }

    #[test]
    fn a_turn_is_followed_from_its_start_to_its_end() {
        assert_eq!(
            said(
                r#"{"session_id":"01a2a46c-e09b-71f0-adc4-05af36cc7211","transcript_path":"/home/someone/.codex/sessions/2026/12/23/rollout.jsonl","cwd":"/work","hook_event_name":"SessionStart","model":"gpt-5.4","permission_mode":"default","source":"startup"}"#
            ),
            Some(
                AgentEvent::new(AgentEventKind::Started)
                    .conversation("01a2a46c-e09b-71f0-adc4-05af36cc7211")
                    .model("gpt-5.4")
            )
        );
        assert_eq!(
            said(r#"{"hook_event_name":"SessionStart","source":"compact"}"#),
            None
        );
        assert_eq!(
            said(
                r#"{"turn_id":"01a2a46d","hook_event_name":"UserPromptSubmit","permission_mode":"default","prompt":"Run the tests."}"#
            ),
            plain(AgentEventKind::TurnStarted)
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"},"tool_use_id":"call2"}"#
            ),
            plain(AgentEventKind::Active)
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"},"tool_response":"ok\n","tool_use_id":"call2"}"#
            ),
            plain(AgentEventKind::Unblocked)
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"\nAll done.\n\nNothing else."}"#
            ),
            Some(AgentEvent::new(AgentEventKind::TurnEnded).detail("All done."))
        );
        assert_eq!(
            said(
                r#"{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":null}"#
            ),
            plain(AgentEventKind::TurnEnded)
        );
        assert_eq!(
            said(r#"{"hook_event_name":"Interrupt","permission_mode":"default"}"#),
            Some(AgentEvent::new(AgentEventKind::TurnEnded).detail("Interrupted."))
        );
    }

    #[test]
    fn a_turn_ends_when_the_model_does_not_answer() {
        let answered = |kind: &str, status: &str, error: &str| {
            said(&format!(
                r#"{{"kind":"{kind}","attempt_number":1,"hook_event_name":"PostModelRequest","status":"{status}","error":{error},"token_usage":null,"response_id":null}}"#
            ))
        };
        let ended = |why: &str| Some(AgentEvent::new(AgentEventKind::TurnEnded).detail(why));
        assert_eq!(
            answered(
                "sampling",
                "failed",
                r#""You’ve hit your usage limit. Try again later.""#
            ),
            ended("You’ve hit your usage limit. Try again later.")
        );
        assert_eq!(
            answered(
                "sampling",
                "failed",
                r#""{\"error\":{\"message\":\"bad request on purpose\",\"type\":\"invalid_request_error\"}}""#
            ),
            ended("bad request on purpose")
        );
        assert_eq!(
            answered("sampling", "failed", "null"),
            ended("The turn ended on an error.")
        );
        // An answer is one step of a turn, one that was stopped is told as
        // an interruption, and other requests are not of the turn.
        assert_eq!(answered("sampling", "completed", "null"), None);
        assert_eq!(answered("sampling", "cancelled", "null"), None);
        assert_eq!(answered("compaction", "failed", "null"), None);
    }

    #[test]
    fn a_wait_says_what_is_waited_for() {
        let asks = |event: &str, tool: &str, input: &str| {
            let payload = format!(
                r#"{{"permission_mode":"default","hook_event_name":"{event}","tool_name":"{tool}","tool_input":{input}}}"#
            );
            let event = said(&payload).expect("an event");
            assert_eq!(event.kind, AgentEventKind::Blocked);
            assert_eq!(event.key, "");
            event.detail
        };
        let permission = "PermissionRequest";
        assert_eq!(
            asks(
                permission,
                "Bash",
                r#"{"command":"touch /out.txt","description":"May I write it?"}"#
            ),
            "Bash: May I write it?"
        );
        assert_eq!(
            asks(permission, "Bash", r#"{"command":"rm -r build\nls"}"#),
            "Bash: rm -r build"
        );
        assert_eq!(
            asks(
                permission,
                "apply_patch",
                r#"{"command":"*** Begin Patch\n*** Add File: /work/src/probe.txt\n+hi\n*** End Patch"}"#
            ),
            "apply_patch: probe.txt"
        );
        assert_eq!(asks(permission, "apply_patch", "{}"), "apply_patch");
        assert_eq!(
            asks(permission, "mcp__tracker__create", r#"{"command":7}"#),
            "mcp__tracker__create"
        );
        // A question is told by the tool that asks it.
        assert_eq!(
            asks(
                "PreToolUse",
                "request_user_input",
                r#"{"questions":[{"id":"c","header":"Color","question":"Which color?","options":[{"label":"red","description":"r"}]}]}"#
            ),
            "Which color?"
        );
        assert_eq!(
            asks("PreToolUse", "request_user_input", "{}"),
            "A question."
        );
    }

    #[test]
    fn a_sub_agent_waits_under_its_own_key() {
        let within = |event: &str| {
            said(&format!(
                r#"{{"session_id":"01a2a46e","agent_id":"01a2a46f","agent_type":"default","hook_event_name":"{event}","kind":"sampling","status":"failed","tool_name":"Bash","tool_input":{{"command":"ls"}}}}"#
            ))
        };
        assert_eq!(
            within("PermissionRequest"),
            Some(
                AgentEvent::new(AgentEventKind::Blocked)
                    .key("01a2a46f")
                    .detail("Bash: ls")
            )
        );
        for over in ["PostToolUse", "SubagentStop"] {
            assert_eq!(
                within(over),
                Some(AgentEvent::new(AgentEventKind::Unblocked).key("01a2a46f")),
                "{over}"
            );
        }
        // What a sub-agent does otherwise says nothing of the session.
        for event in ["UserPromptSubmit", "PreToolUse", "PostModelRequest", "Stop"] {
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
            r#"{"hook_event_name":"SubagentStart","agent_id":"01a2a46f"}"#,
            r#"{"hook_event_name":"PreCompact","trigger":"manual"}"#,
            r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","review_only":true}"#,
            r#"{"hook_event_name":"SessionEnd","reason":"other"}"#,
            r#"{"hook_event_name":"SomethingNew"}"#,
        ] {
            assert_eq!(said(payload), None, "{payload}");
        }
    }
}
