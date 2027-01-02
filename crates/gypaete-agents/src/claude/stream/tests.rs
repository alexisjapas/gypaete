//! What is heard here has the form of what Claude Code 2.1.358 wrote, with
//! the fields that are read.

use std::ffi::OsString;

use gypaete_proto::{ConversationReply, ConversationRequest, Entry};

use super::*;
use crate::Conversation;

const CWD: &str = "/work/tides";

/// A conversation whose program has answered what it can do.
struct Run(Conversation);

impl Run {
    /// One that was started with a mode: nothing more is asked of it.
    fn new() -> Self {
        Self::started_with(&["--permission-mode", "default"], &json!({}))
    }

    /// One that was started with `args`, and whose settings are `effective`.
    fn started_with(args: &[&str], effective: &Value) -> Self {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut run = Self(Conversation::new(PathBuf::from(CWD), &args, Vec::new()));
        let asked = run.written();
        assert_eq!(asked[0]["request"]["subtype"], "initialize");
        assert_eq!(asked[1]["request"]["subtype"], "get_settings");
        run.hears(json!({"type": "control_response", "response": {
            "subtype": "success",
            "request_id": asked[0]["request_id"],
            "response": {
                "commands": [
                    {"name": "compact", "description": "Free up context", "argumentHint": "<what>"},
                    {"name": "color", "description": "Of the prompt"},
                    {"name": "__inner", "description": "Not for a person"},
                ],
                "models": [
                    {"value": "default", "resolvedModel": "claude-opus-5-6",
                     "displayName": "Default"},
                    {"value": "opus", "resolvedModel": "claude-opus-5-6",
                     "displayName": "Opus 5.6", "description": "For complex work",
                     "supportedEffortLevels": ["low", "high"]},
                    {"value": "haiku", "resolvedModel": "claude-haiku-5-5",
                     "displayName": "Haiku 5.5"},
                ],
                "current_permission_mode": "default",
            },
        }}));
        run.hears(json!({"type": "control_response", "response": {
            "subtype": "success",
            "request_id": asked[1]["request_id"],
            "response": {"applied": {"model": "claude-haiku-5-5", "effort": "low"},
                "effective": effective},
        }}));
        run
    }

    fn hears(&mut self, line: Value) {
        self.0.heard(line.to_string().as_bytes());
    }

    fn written(&mut self) -> Vec<Value> {
        let lines = self.0.take_lines();
        lines
            .iter()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect()
    }

    fn asks(&mut self, request: ConversationRequest) -> ConversationReply {
        self.0.asked(&request).expect("an answer")
    }

    /// Says something, which the program begins to read.
    fn says(&mut self, text: &str) -> Value {
        let reply = self.asks(ConversationRequest::Say(Say {
            key: text.to_owned(),
            text: text.to_owned(),
            pictures: Vec::new(),
        }));
        assert_eq!(reply, ConversationReply::Ok);
        let line = self.written().pop().expect("a message");
        self.hears(
            json!({"type": "command_lifecycle", "command_uuid": line["uuid"],
            "state": "started"}),
        );
        self.hears(
            json!({"type": "system", "subtype": "init", "model": "claude-haiku-5-5",
            "permissionMode": "default", "terminal_slash_commands": ["color"]}),
        );
        // What it is about is asked with the first message.
        self.written();
        line
    }

    fn event(&mut self, event: Value) {
        self.hears(json!({"type": "stream_event", "event": event, "parent_tool_use_id": null}));
    }

    fn uses(&mut self, id: &str, tool: &str, input: Value) {
        self.hears(
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {
                "model": "claude-haiku-5-5",
                "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}],
            }}),
        );
    }

    fn gave(&mut self, id: &str, content: Value, result: Value) {
        self.hears(
            json!({"type": "user", "parent_tool_use_id": null, "message": {
            "role": "user",
            "content": [{"type": "tool_result", "tool_use_id": id, "content": content}],
        }, "tool_use_result": result}),
        );
    }

    fn ends(&mut self) {
        self.hears(
            json!({"type": "result", "subtype": "success", "is_error": false,
            "num_turns": 1, "terminal_reason": "completed", "result": "",
            "modelUsage": {"claude-haiku-5-5": {"contextWindow": 1000}}}),
        );
    }

    fn entries(&self) -> Vec<Entry> {
        self.0.thread().all().cloned().collect()
    }

    fn last(&self) -> EntryKind {
        self.entries().pop().expect("an entry").what
    }

    fn last_step(&self) -> Step {
        match self.last() {
            EntryKind::Step(step) => step,
            other => panic!("not a step: {other:?}"),
        }
    }

    fn requests(&self) -> Vec<AgentRequest> {
        self.0.state().requests.clone()
    }
}

fn words(text: &str, open: bool) -> EntryKind {
    EntryKind::Words {
        text: text.to_owned(),
        open,
    }
}

#[test]
fn what_it_can_do_is_known_before_anything_is_said() {
    let run = Run::new();
    let state = run.0.state();
    assert!(state.ready);
    assert_eq!(state.choice.model, "haiku");
    assert_eq!(state.choice.effort, "low");
    assert_eq!(state.mode, "default");
    let abilities = run.0.thread().abilities();
    let models: Vec<&str> = abilities.models.iter().map(|model| &*model.name).collect();
    assert_eq!(models, ["opus", "haiku"]);
    assert_eq!(abilities.models[0].efforts, ["low", "high"]);
    assert_eq!(abilities.modes.len(), MODES.len());
    assert_eq!(abilities.commands[0].takes, "<what>");
    assert_eq!(abilities.commands.len(), 2);
}

#[test]
fn a_turn_is_told_as_it_is_written() {
    let mut run = Run::new();
    let line = run.says("Hello");
    assert_eq!(line["message"]["content"], "Hello");
    assert_eq!(run.0.thread().abilities().commands.len(), 1, "no /color");
    assert!(run.0.state().unread.is_empty());
    assert_ne!(run.0.state().turn_unix_ms, 0);

    run.event(json!({"type": "message_start"}));
    run.event(json!({"type": "content_block_start", "content_block": {"type": "text"}}));
    run.event(
        json!({"type": "content_block_delta", "delta": {"type": "text_delta",
        "text": "Hi"}}),
    );
    run.event(
        json!({"type": "content_block_delta", "delta": {"type": "text_delta",
        "text": " there"}}),
    );
    assert_eq!(run.last(), words("Hi there", true));
    run.hears(
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {
            "model": "claude-haiku-5-5", "content": [{"type": "text", "text": "Hi there."}],
            "usage": {"input_tokens": 100, "cache_read_input_tokens": 200, "output_tokens": 5},
        }}),
    );
    run.event(json!({"type": "content_block_stop"}));
    run.event(json!({"type": "message_stop"}));
    run.ends();
    let entries = run.entries();
    assert_eq!(entries.len(), 3);
    assert!(matches!(&entries[0].what, EntryKind::Said(said) if said.text == "Hello"));
    assert_eq!(entries[1].what, words("Hi there.", false));
    assert!(matches!(
        entries[2].what,
        EntryKind::Ended {
            how: TurnEnd::Done,
            ..
        }
    ));
    assert_eq!(run.0.state().turn_unix_ms, 0);
    assert_eq!(run.0.state().filled, 31);
}

#[test]
fn what_is_said_meanwhile_waits_and_can_be_taken_back() {
    let mut run = Run::new();
    run.says("Hello");
    let say = ConversationRequest::Say(Say {
        key: "later".to_owned(),
        text: "And this".to_owned(),
        pictures: vec![gypaete_proto::SaidPicture {
            media_type: "image/png".to_owned(),
            data: b"gypaete".to_vec(),
        }],
    });
    run.asks(say.clone());
    // A client that does not know whether it was received says it again.
    run.asks(say);
    let lines = run.written();
    assert_eq!(lines.len(), 1);
    let content = &lines[0]["message"]["content"];
    assert_eq!(content[0]["source"]["data"], "Z3lwYWV0ZQ==");
    assert_eq!(content[1]["text"], "And this");
    assert_eq!(run.0.state().unread[0].pictures, 1);

    let take_back = ConversationRequest::TakeBack("later".to_owned());
    assert_eq!(run.asks(take_back.clone()), ConversationReply::Ok);
    let uuid = &lines[0]["uuid"];
    assert_eq!(&run.written()[0]["request"]["message_uuid"], uuid);
    run.hears(json!({"type": "command_lifecycle", "command_uuid": uuid, "state": "cancelled"}));
    assert!(run.0.state().unread.is_empty());
    assert_eq!(run.entries().len(), 1);
    assert!(matches!(run.asks(take_back), ConversationReply::Error(_)));
}

#[test]
fn a_change_is_asked_for_then_shown_as_it_was_made() {
    let mut run = Run::new();
    run.says("Repair it");
    run.event(json!({"type": "content_block_start", "content_block": {
        "type": "tool_use", "id": "t1", "name": "Edit", "input": {}}}));
    assert_eq!(run.last_step().kind, StepKind::Change);
    let input = json!({"file_path": "/work/tides/src/forecast.ts", "old_string": "one",
        "new_string": "two\nthree"});
    run.uses("t1", "Edit", input.clone());
    assert_eq!(run.last_step().what, "src/forecast.ts");
    assert_eq!(run.last_step().state, StepState::Running);

    let edits = json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"});
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "Edit", "input": input, "tool_use_id": "t1",
        "permission_suggestions": [edits]}}),
    );
    let asked = run.requests();
    assert_eq!(
        Some(asked[0].entry),
        run.entries().last().map(|entry| entry.id)
    );
    let RequestKind::Step(asked) = &asked[0].what else {
        panic!("a step");
    };
    let change = asked.step.change.as_ref().expect("what is to change");
    assert_eq!((change.added, change.removed), (2, 1));
    assert_eq!(asked.always, "every change to a file, in this conversation");

    let allow = ConversationRequest::Answer {
        id: "r1".to_owned(),
        answer: RequestAnswer::Allowed { always: true },
    };
    assert_eq!(run.asks(allow.clone()), ConversationReply::Ok);
    let answer = &run.written()[0]["response"];
    assert_eq!(answer["request_id"], "r1");
    assert_eq!(answer["response"]["behavior"], "allow");
    assert_eq!(answer["response"]["updatedInput"], input);
    assert_eq!(answer["response"]["updatedPermissions"], json!([edits]));
    assert!(run.requests().is_empty());
    assert!(matches!(run.asks(allow), ConversationReply::Error(_)));

    run.gave(
        "t1",
        json!("The file was updated"),
        json!({"filePath": "/work/tides/src/forecast.ts", "structuredPatch": [{
            "oldStart": 41, "oldLines": 2, "newStart": 41, "newLines": 3,
            "lines": [" before", "-one", "+two", "+three", "\\ No newline at end of file"]}]}),
    );
    let step = run.last_step();
    assert_eq!(step.state, StepState::Done);
    assert!(step.output.is_empty());
    let change = step.change.expect("the change");
    let lines: Vec<(LineChange, u32, u32)> = change
        .lines
        .iter()
        .map(|line| (line.kind, line.old, line.new))
        .collect();
    assert_eq!(
        lines,
        [
            (LineChange::Hunk, 41, 41),
            (LineChange::Context, 41, 41),
            (LineChange::Removed, 42, 0),
            (LineChange::Added, 0, 42),
            (LineChange::Added, 0, 43),
            (LineChange::Note, 0, 0),
        ]
    );
    assert_eq!((change.added, change.removed, change.more), (2, 1, false));
}

#[test]
fn a_file_that_is_created_is_shown_up_to_a_length() {
    let content = "line\n".repeat(AT_FIRST.lines + 30);
    let change = change_made(
        &json!({"type": "create", "filePath": "/work/tides/new.txt", "content": content,
            "structuredPatch": []}),
        Path::new(CWD),
    )
    .expect("a change");
    assert!(change.created && change.more);
    assert_eq!(change.path, "new.txt");
    assert_eq!(change.added, AT_FIRST.lines as u64 + 30);
    assert_eq!(change.lines.len(), AT_FIRST.lines);
    assert_eq!(change.lines[1].new, 2);
}

#[test]
fn our_commands_are_told_without_where_we_are_installed() {
    let command = "git status && /nix/store/x-gypaete/bin/gypaete ready --help";
    let step = step("Bash", &json!({"command": command}), Path::new(CWD));
    assert_eq!(step.what, "git status && gypaete ready --help");
    // What is to be allowed is the command as it is.
    assert_eq!(step.detail, command);
}

#[test]
fn a_step_given_up_for_what_was_said_meanwhile_did_not_fail() {
    let mut run = Run::new();
    run.says("Clean up");
    run.uses("t1", "Bash", json!({"command": "ls"}));
    run.hears(
        json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": "t1", "is_error": true,
            "content": "[Tool call skipped: the turn paused before this call ran.]"}]}}),
    );
    let step = run.last_step();
    assert_eq!(step.state, StepState::Refused);
    assert!(step.output.is_empty());
}

#[test]
fn a_command_that_is_refused_was_not_run() {
    let mut run = Run::new();
    run.says("Clean up");
    let input = json!({"command": "rm -r build\nls", "description": "Remove what was built"});
    run.uses("t1", "Bash", input.clone());
    let rule = json!({"type": "addRules", "behavior": "allow", "destination": "localSettings",
        "rules": [{"toolName": "Bash", "ruleContent": "rm -r build"}]});
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "input": input, "tool_use_id": "t1",
        "permission_suggestions": [rule,
            {"type": "setMode", "mode": "acceptEdits", "destination": "session"}]}}),
    );
    let asked = run.requests();
    let RequestKind::Step(asked) = &asked[0].what else {
        panic!("a step");
    };
    assert_eq!(asked.step.what, "rm -r build");
    assert_eq!(asked.step.detail, "rm -r build\nls");
    assert_eq!(asked.why, "Remove what was built");
    assert_eq!(asked.always, "rm -r build");
    assert_eq!(run.0.stream_waits(), json!([rule]), "and nothing more");

    run.asks(ConversationRequest::Answer {
        id: "r1".to_owned(),
        answer: RequestAnswer::Refused("keep it".to_owned()),
    });
    let answer = run.written()[0]["response"]["response"].clone();
    assert_eq!(answer["behavior"], "deny");
    assert!(answer.get("interrupt").is_none());
    let message = answer["message"].as_str().expect("words");
    assert!(message.starts_with("The user doesn't want to proceed"));
    assert!(message.ends_with("the user said:\nkeep it"));

    run.hears(
        json!({"type": "user", "message": {"content": [{"type": "tool_result",
        "tool_use_id": "t1", "is_error": true, "content": message}]}}),
    );
    assert_eq!(run.last_step().state, StepState::Refused);
    assert!(run.last_step().output.is_empty());
}

#[test]
fn a_request_it_withdraws_is_no_longer_asked() {
    let mut run = Run::new();
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"},
        "tool_use_id": "t1"}}),
    );
    assert_eq!(run.requests().len(), 1);
    run.hears(json!({"type": "control_cancel_request", "request_id": "r1"}));
    assert!(run.requests().is_empty());
    // And one that nobody knows is answered.
    run.hears(json!({"type": "control_request", "request_id": "r2",
        "request": {"subtype": "something_new"}}));
    assert_eq!(run.written()[0]["response"]["subtype"], "error");
}

impl Run {
    /// What is asked of the user for the use of a tool, and all of it.
    fn asked_for(&mut self, tool: &str, input: Value) -> (AskedStep, AskedStep) {
        self.hears(
            json!({"type": "control_request", "request_id": "r1", "request": {
            "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": "t1"}}),
        );
        let asked = self.requests().pop().expect("a request").what;
        let RequestKind::Step(asked) = asked else {
            panic!("a step, and not {asked:?}");
        };
        let whole = self.asks(ConversationRequest::ReadAsked("r1".to_owned()));
        let ConversationReply::Asked(whole) = whole else {
            panic!("all of it, and not {whole:?}");
        };
        (*asked, *whole)
    }
}

/// Whether something is in what the user reads before allowing it.
fn is_read(asked: &AskedStep, words: &str) -> bool {
    let step = &asked.step;
    let about = if step.detail.is_empty() {
        &step.what
    } else {
        &step.detail
    };
    let lines = step.change.iter().flat_map(|change| &change.lines);
    about.contains(words)
        || asked.given.iter().any(|given| given.value.contains(words))
        || lines.into_iter().any(|line| line.text.contains(words))
}

#[test]
fn all_that_a_tool_is_given_is_read_before_it_is_allowed() {
    let address = format!("https://example.org/{}?end", "a".repeat(600));
    let cases = [
        (
            "WebFetch",
            json!({"url": address, "prompt": "Sum it up"}),
            vec![address.as_str(), "Sum it up"],
        ),
        (
            "WebSearch",
            json!({"query": "tides", "allowed_domains": ["example.org"]}),
            vec!["tides", "example.org"],
        ),
        (
            "Grep",
            json!({"pattern": "password", "path": "/etc", "glob": "*.conf"}),
            vec!["password", "/etc", "*.conf"],
        ),
        (
            "Glob",
            json!({"pattern": "**/*.key", "path": "/home"}),
            vec!["**/*.key", "/home"],
        ),
        (
            "Read",
            json!({"file_path": "/etc/hosts", "offset": 12}),
            vec!["/etc/hosts", "12"],
        ),
        (
            "Bash",
            json!({"command": "make\nmake install", "dangerouslyDisableSandbox": true}),
            vec!["make\nmake install", "true"],
        ),
        (
            "Edit",
            json!({"file_path": "/elsewhere/a", "old_string": "one", "new_string": "two",
                "replace_all": true}),
            vec!["/elsewhere/a", "one", "two", "true"],
        ),
        (
            "NotebookEdit",
            json!({"notebook_path": "/elsewhere/b.ipynb", "new_source": "print(1)"}),
            vec!["/elsewhere/b.ipynb", "print(1)"],
        ),
        (
            "Agent",
            json!({"description": "Look around", "prompt": "Read it all",
                "subagent_type": "Explore"}),
            vec!["Look around", "Read it all", "Explore"],
        ),
        (
            "Skill",
            json!({"skill": "deploy", "args": "--now"}),
            vec!["deploy", "--now"],
        ),
        (
            "mcp__mail__send",
            json!({"to": ["someone"], "query": "Hello"}),
            vec!["someone", "Hello"],
        ),
    ];
    for (tool, input, read) in cases {
        let (asked, whole) = Run::new().asked_for(tool, input);
        for words in read {
            assert!(is_read(&asked, words), "{tool}, {words}: {asked:?}");
        }
        assert_eq!(asked.left, 0, "{tool}");
        assert_eq!(asked, whole, "{tool}: nothing more is to be read");
    }
}

#[test]
fn what_is_too_long_to_be_read_at_once_says_so_and_can_be_read_whole() {
    let more = AT_FIRST.lines + 30;
    let long = format!("{}the end", "x".repeat(AT_FIRST.line));
    let content = format!("{long}\n{}last one\n", "line\n".repeat(more - 2));
    let input = json!({"file_path": "/elsewhere/new", "content": content});
    let (asked, whole) = Run::new().asked_for("Write", input);
    let change = asked.step.change.as_ref().expect("a change");
    assert_eq!(change.added, more as u64);
    assert!(change.more && change.lines[0].cut);
    assert_eq!(asked.left, 31, "those that are missing, and the one cut");
    assert!(!is_read(&asked, "last one") && !is_read(&asked, "the end"));
    assert_eq!(whole.left, 0);
    assert!(is_read(&whole, "last one") && is_read(&whole, "the end"));
    let change = whole.step.change.expect("a change");
    assert!(!change.more && change.lines.len() == more);

    let command = format!("{}rm -r build", "echo one\n".repeat(DETAIL_LENGTH / 9 + 1));
    let mut run = Run::new();
    let (asked, whole) = run.asked_for("Bash", json!({"command": command}));
    assert!(asked.left > 0 && !is_read(&asked, "rm -r build"));
    assert_eq!(whole.step.detail, command);

    // There is nothing more to read once it is answered.
    run.asks(ConversationRequest::Answer {
        id: "r1".to_owned(),
        answer: RequestAnswer::Refused(String::new()),
    });
    let again = run.asks(ConversationRequest::ReadAsked("r1".to_owned()));
    assert!(matches!(again, ConversationReply::Error(_)), "{again:?}");
}

#[test]
fn a_plan_has_what_would_be_allowed_with_it() {
    let mut run = Run::new();
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "ExitPlanMode", "tool_use_id": "t1",
        "input": {"plan": "# Repair", "allowedPrompts": [{"tool": "Bash", "prompt": "push"}]}}}),
    );
    let RequestKind::Plan(plan) = &run.requests()[0].what else {
        panic!("a plan");
    };
    assert!(plan.starts_with("# Repair") && plan.contains("allowedPrompts"));
    assert!(plan.contains("push"), "{plan}");
}

#[test]
fn questions_are_asked_and_answered_in_its_own_words() {
    let mut run = Run::new();
    run.says("Ask me");
    let input = json!({"questions": [
        {"question": "Which colour?", "header": "Colour", "multiSelect": false, "options": [
            {"label": "Blue", "description": "As the sea"}, {"label": "Red"}]},
        {"question": "Which fruits?", "header": "Fruits", "multiSelect": true, "options": [
            {"label": "Apple"}, {"label": "Pear"}]},
    ]});
    run.uses("t1", "AskUserQuestion", input.clone());
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": input,
        "tool_use_id": "t1"}}),
    );
    let asked = run.requests();
    let RequestKind::Questions(questions) = &asked[0].what else {
        panic!("questions");
    };
    assert_eq!(questions[0].choices[0].about, "As the sea");
    assert!(!questions[0].several && questions[1].several);

    run.asks(ConversationRequest::Answer {
        id: "r1".to_owned(),
        answer: RequestAnswer::Questions(vec![
            ChosenAnswer {
                chosen: Vec::new(),
                words: " green ".to_owned(),
            },
            ChosenAnswer {
                chosen: vec!["Apple".to_owned(), "Pear".to_owned()],
                words: String::new(),
            },
        ]),
    });
    let answers = json!({"Which colour?": "green", "Which fruits?": "Apple, Pear"});
    let written = run.written();
    let allowed = &written[0]["response"]["response"]["updatedInput"];
    assert_eq!(allowed["answers"], answers);
    assert_eq!(allowed["questions"], input["questions"]);
    run.gave(
        "t1",
        json!("The user answered"),
        json!({"answers": answers}),
    );
    assert_eq!(
        run.last_step().output,
        "Which colour? green\nWhich fruits? Apple, Pear"
    );
}

#[test]
fn a_plan_is_agreed_on_with_what_comes_after_it() {
    let mut run = Run::new();
    run.hears(
        json!({"type": "control_request", "request_id": "r1", "request": {
        "subtype": "can_use_tool", "tool_name": "ExitPlanMode", "input": {"plan": "# Repair"},
        "tool_use_id": "t1"}}),
    );
    assert_eq!(
        run.requests()[0].what,
        RequestKind::Plan("# Repair".to_owned())
    );
    run.written();
    run.asks(ConversationRequest::Answer {
        id: "r1".to_owned(),
        answer: RequestAnswer::Allowed { always: true },
    });
    let answer = &run.written()[0]["response"]["response"];
    assert_eq!(answer["updatedPermissions"][0]["mode"], "acceptEdits");
}

#[test]
fn a_turn_that_is_stopped_is_told_so() {
    let mut run = Run::new();
    assert_eq!(
        run.asks(ConversationRequest::Interrupt),
        ConversationReply::Ok
    );
    assert!(run.written().is_empty(), "nothing is under way");
    run.says("Wait");
    run.uses("t1", "Bash", json!({"command": "sleep 9"}));
    run.asks(ConversationRequest::Interrupt);
    assert_eq!(run.written()[0]["request"]["subtype"], "interrupt");
    run.hears(
        json!({"type": "user", "message": {"content": [{"type": "tool_result",
        "tool_use_id": "t1", "is_error": true, "content": "The user doesn't want"}]}}),
    );
    run.hears(
        json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
        "num_turns": 2, "terminal_reason": "aborted_tools", "errors": ["a diagnostic"]}),
    );
    let entries = run.entries();
    assert!(matches!(&entries[1].what,
        EntryKind::Step(step) if step.state == StepState::Refused));
    assert!(matches!(&entries[2].what,
        EntryKind::Ended { how: TurnEnd::Interrupted, words, .. } if words.is_empty()));
}

#[test]
fn a_turn_that_fails_says_why_once() {
    let mut run = Run::new();
    run.says("Hello");
    run.hears(
        json!({"type": "assistant", "error": "authentication_failed", "message": {
        "model": "<synthetic>", "content": [{"type": "text", "text": "Please run /login"}]}}),
    );
    run.hears(
        json!({"type": "result", "subtype": "success", "is_error": true, "num_turns": 1,
        "result": "Please run /login"}),
    );
    let entries = run.entries();
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[1].what,
        EntryKind::Ended { how: TurnEnd::Failed, words, .. } if words == "Please run /login"));
}

#[test]
fn what_it_does_by_itself_is_no_turn() {
    let mut run = Run::new();
    run.says("/model opus");
    run.hears(
        json!({"type": "assistant", "message": {"model": "<synthetic>",
        "content": [{"type": "text", "text": "Set model to Opus"}]}}),
    );
    run.hears(
        json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 0,
        "result": "Set model to Opus", "local_command": "model"}),
    );
    assert_eq!(run.last(), words("Set model to Opus", false));
    assert_eq!(run.0.state().turn_unix_ms, 0);
    let asked = run.written();
    assert_eq!(asked[0]["request"]["subtype"], "get_settings");
    run.hears(
        json!({"type": "control_response", "response": {"subtype": "success",
        "request_id": asked[0]["request_id"],
        "response": {"applied": {"model": "claude-opus-5-6", "effort": "high"}}}}),
    );
    assert_eq!(run.0.state().choice.model, "opus");
    assert_eq!(run.0.state().choice.effort, "high");
}

#[test]
fn what_runs_in_the_background_is_followed_until_it_ends() {
    let mut run = Run::new();
    run.says("Build");
    run.uses(
        "t1",
        "Bash",
        json!({"command": "make", "run_in_background": true}),
    );
    run.hears(
        json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [
        {"task_id": "b1", "task_type": "local_bash", "description": "Build it",
         "start_time": 12}]}),
    );
    run.hears(
        json!({"type": "system", "subtype": "task_started", "task_id": "b1",
        "tool_use_id": "t1", "is_backgrounded": true}),
    );
    run.gave("t1", json!("Running in background"), json!({"stdout": ""}));
    assert_eq!(run.last_step().state, StepState::Left);
    let task = &run.0.state().background[0];
    assert_eq!((task.what.as_str(), task.agent), ("Build it", false));
    assert_eq!(task.entry, run.entries()[1].id);
    run.ends();

    assert_eq!(
        run.asks(ConversationRequest::StopTask("b1".to_owned())),
        ConversationReply::Ok
    );
    assert_eq!(run.written()[0]["request"]["task_id"], "b1");
    run.hears(
        json!({"type": "system", "subtype": "task_notification", "task_id": "b1",
        "tool_use_id": "t1", "status": "completed"}),
    );
    run.hears(json!({"type": "system", "subtype": "background_tasks_changed", "tasks": []}));
    assert!(run.0.state().background.is_empty());
    assert!(matches!(&run.entries()[1].what,
        EntryKind::Step(step) if step.state == StepState::Done));
}

#[test]
fn the_steps_of_an_agent_it_started_are_within_its_own() {
    let mut run = Run::new();
    run.says("Look around");
    run.uses(
        "t1",
        "Agent",
        json!({"description": "List the files", "prompt": "Go"}),
    );
    run.hears(
        json!({"type": "assistant", "parent_tool_use_id": "t1", "message": {
        "model": "claude-haiku-5-5", "content": [{"type": "tool_use", "id": "t2",
        "name": "Read", "input": {"file_path": "/elsewhere/notes.txt"}}]}}),
    );
    let entries = run.entries();
    assert_eq!(entries[2].within, entries[1].id);
    assert_eq!(run.last_step().what, "/elsewhere/notes.txt");
    run.gave(
        "t2",
        json!("1\thello"),
        json!({"type": "text", "file": {"content": "hello\nworld\n", "numLines": 3}}),
    );
    assert_eq!(run.last_step().output, "2 lines");
    run.gave(
        "t1",
        json!([{"type": "text", "text": "[hand-back] one file"}]),
        json!({"content": [{"type": "text", "text": "One file."}]}),
    );
    assert!(matches!(&run.entries()[1].what,
        EntryKind::Step(step) if step.output == "One file." && step.state == StepState::Done));
}

#[test]
fn what_it_says_of_its_account_is_told_once() {
    let mut run = Run::new();
    run.hears(
        json!({"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {
        "five_hour": {"utilization": 0.25, "resetsAt": 1_798_848_600},
        "seven_day": {"utilization": 0.5}}}}),
    );
    let usage = run.0.take_usage().expect("limits");
    assert_eq!(usage.agent, "claude");
    assert_eq!(usage.limits[0].minutes, UsageLimit::FIVE_HOURS);
    assert!((usage.limits[0].used_percent - 25.).abs() < 0.01);
    assert_eq!(usage.limits[1].resets_at, 0);
    assert_eq!(run.0.take_usage(), None);
}

#[test]
fn what_it_forgets_and_what_is_not_known_are_told_or_passed_over() {
    let mut run = Run::new();
    let before = run.0.thread().number();
    run.0.heard(b"[gypaete: setting up this worktree]");
    run.0.heard(b"");
    run.hears(json!({"type": "a_later_one"}));
    run.hears(json!([1, 2]));
    assert_eq!(run.0.thread().number(), before);
    run.hears(json!({"type": "system", "subtype": "compact_boundary"}));
    assert!(matches!(
        run.last(),
        EntryKind::Notice {
            kind: NoticeKind::SummedUp,
            ..
        }
    ));
}

#[test]
fn a_clear_leaves_nothing_and_what_comes_next_has_a_title_of_its_own() {
    let mut run = Run::new();
    run.says("Repair the tides");
    let of_before = run.entries().last().expect("what was said").id;
    run.says("/clear");
    run.hears(json!({"type": "conversation_reset", "trigger": "clear"}));
    run.hears(json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 0}));
    assert!(run.entries().is_empty());
    assert_eq!(run.0.state().turn_unix_ms, 0);
    // The tab is called as a new one is.
    assert_eq!(run.0.take_title().as_deref(), Some(""));

    run.written();
    let uuid = {
        run.asks(ConversationRequest::Say(Say {
            key: "next".to_owned(),
            text: "Draw the moon".to_owned(),
            pictures: Vec::new(),
        }));
        run.written()[0]["uuid"].clone()
    };
    run.hears(json!({"type": "command_lifecycle", "command_uuid": uuid, "state": "started"}));
    let asked = run.written();
    assert_eq!(asked[0]["request"]["description"], "Draw the moon");
    let entries = run.entries();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].id > of_before);
}

#[test]
fn it_starts_in_the_mode_of_its_terminal_unless_another_was_chosen() {
    let mut run = Run::started_with(&["--model", "opus"], &json!({}));
    let asked = run.written();
    assert_eq!(asked.len(), 1);
    let usual = json!({"subtype": "set_permission_mode", "mode": "auto"});
    assert_eq!(asked[0]["request"], usual);
    // Where it is not to be had, nothing is said of it.
    run.hears(
        json!({"type": "control_response", "response": {"subtype": "error",
        "request_id": asked[0]["request_id"], "error": "auto mode disabled by settings"}}),
    );
    assert!(run.entries().is_empty());
    assert_eq!(run.0.state().mode, "default");

    let chosen = json!({"permissions": {"defaultMode": "default"}});
    assert!(Run::started_with(&[], &chosen).written().is_empty());
    for args in [
        &["--permission-mode", "default"][..],
        &["--permission-mode=default"],
        &["--dangerously-skip-permissions"],
    ] {
        let mut run = Run::started_with(args, &json!({}));
        assert!(run.written().is_empty(), "{args:?}");
    }
}

#[test]
fn what_the_user_changes_is_asked_and_a_refusal_is_told() {
    let mut run = Run::new();
    run.asks(ConversationRequest::SetMode("plan".to_owned()));
    run.asks(ConversationRequest::SetChoice(AgentChoice {
        agent: String::new(),
        model: "opus".to_owned(),
        effort: "high".to_owned(),
    }));
    let asked = run.written();
    assert_eq!(asked[0]["request"]["mode"], "plan");
    assert_eq!(asked[1]["request"]["model"], "opus");
    assert_eq!(asked[2]["request"]["settings"]["effortLevel"], "high");
    assert_eq!(asked[3]["request"]["subtype"], "get_settings");
    assert_eq!(run.0.state().choice.model, "opus");
    run.hears(json!({"type": "system", "subtype": "status", "permissionMode": "plan"}));
    assert_eq!(run.0.state().mode, "plan");
    run.hears(
        json!({"type": "control_response", "response": {"subtype": "error",
        "request_id": asked[1]["request_id"], "error": "no such model"}}),
    );
    let EntryKind::Notice { words, .. } = run.last() else {
        panic!("a notice");
    };
    assert_eq!(words, "Could not change the model: no such model");
}

#[test]
fn a_program_that_ended_takes_nothing_more() {
    let mut run = Run::new();
    run.says("Hello");
    run.0.ended("it was killed");
    assert!(matches!(
        run.last(),
        EntryKind::Ended {
            how: TurnEnd::Failed,
            ..
        }
    ));
    let reply = run.asks(ConversationRequest::Say(Say {
        text: "Still there?".to_owned(),
        ..Say::default()
    }));
    assert!(matches!(reply, ConversationReply::Error(_)));
    assert!(matches!(
        run.asks(ConversationRequest::Next { run: 0, seen: 0 }),
        ConversationReply::Update(_)
    ));
}

#[test]
fn what_it_is_about_is_asked_once_and_not_of_a_command() {
    let mut run = Run::new();
    let mut read = |text: &str| {
        run.asks(ConversationRequest::Say(Say {
            key: text.to_owned(),
            text: text.to_owned(),
            pictures: Vec::new(),
        }));
        let uuid = run.written()[0]["uuid"].clone();
        run.hears(json!({"type": "command_lifecycle", "command_uuid": uuid, "state": "started"}));
        run.written()
    };
    assert!(read("/context").is_empty());
    let asked = read("Repair the tides");
    assert!(read("And test").is_empty());
    assert_eq!(asked[0]["request"]["description"], "Repair the tides");
    run.hears(
        json!({"type": "control_response", "response": {"subtype": "success",
        "request_id": asked[0]["request_id"], "response": {"title": "Repair of the tides"}}}),
    );
    assert_eq!(run.0.take_title().as_deref(), Some("Repair of the tides"));
    assert_eq!(run.0.take_title(), None);
}

#[test]
fn names_of_messages_are_those_claude_code_takes() {
    let one = uuid("a key");
    assert_eq!(one, uuid("a key"));
    assert_ne!(one, uuid("another"));
    assert_eq!(one.len(), 36);
    assert_eq!(&one[14..15], "8");
}
