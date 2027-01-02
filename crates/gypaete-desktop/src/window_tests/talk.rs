//! The conversation of an agent that runs without its terminal (ADR 0072).
//! The agent is a script that says what Claude Code says: it answers the
//! first request, then plays one file for each thing it is told.

mod on_the_page;

use serde_json::{Value, json};

use super::gallery::{WIDE, WIDE_AND_NARROW, show};
use super::*;
use crate::menu::Runs;
use crate::places::Place;
use crate::workspace::talk::TalkView;

/// What it does with each line it is told. In its terminal, it says so.
const AGENT: &str = r#"#!/bin/sh
here=${0%/*}/said
turn=0
answer=0
case " $* " in
  *" --print "*) ;;
  *) echo "in its terminal"; exec cat;;
esac
while read -r line; do
  case $line in
    *'"subtype":"initialize"'*) cat "$here/start";;
    *'"subtype":"interrupt"'*) touch "$here/interrupted"; cat "$here/stopped";;
    *'"control_response"'*)
      echo "$line" >> "$here/answers"
      answer=$((answer + 1)); cat "$here/answered-$answer" 2>/dev/null;;
    *'"type":"user"'*)
      echo "$line" >> "$here/told"
      uuid=${line##*'"uuid":"'}; uuid=${uuid%%'"'*}
      if [ -e "$here/waits" ]; then
        echo '{"type":"command_lifecycle","command_uuid":"'$uuid'","state":"queued"}'
      else
        echo '{"type":"command_lifecycle","command_uuid":"'$uuid'","state":"started"}'
        turn=$((turn + 1)); cat "$here/turn-$turn" 2>/dev/null
      fi;;
  esac
done
"#;

fn uses(id: &str, tool: &str, input: &Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null, "message": {
        "model": "claude-opus-5-6",
        "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}})
}

fn gave(id: &str, content: &str, result: &Value) -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]},
        "tool_use_result": result})
}

fn says(text: &str) -> [Value; 2] {
    [
        json!({"type": "stream_event", "parent_tool_use_id": null,
            "event": {"type": "message_start"}}),
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {
            "model": "claude-opus-5-6", "content": [{"type": "text", "text": text}]}}),
    ]
}

/// The start of an answer, which is still being written.
fn begins(text: &str) -> Vec<Value> {
    let event =
        |event: Value| json!({"type": "stream_event", "parent_tool_use_id": null, "event": event});
    vec![
        event(json!({"type": "message_start"})),
        event(json!({"type": "content_block_start", "content_block": {"type": "text"}})),
        event(json!({"type": "content_block_delta",
            "delta": {"type": "text_delta", "text": text}})),
    ]
}

fn asks(id: &str, tool: &str, input: &Value, suggestions: &Value) -> Value {
    json!({"type": "control_request", "request_id": id, "request": {
        "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": id,
        "permission_suggestions": suggestions}})
}

fn ends() -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 1,
        "duration_ms": 72_000, "terminal_reason": "completed", "result": "",
        "modelUsage": {"claude-opus-5-6": {"contextWindow": 200_000}}})
}

const EDIT: &str = "src/forecast.ts";

/// What the agent of the drawings says of the tides.
fn first_turn(migrate: &Value) -> Vec<Value> {
    let search = json!({"pattern": "offset"});
    let read = |file: &str| json!({"file_path": file});
    let edit = json!({"file_path": EDIT, "old_string": "SERVER_OFFSET",
        "new_string": "offsetOf(port.zone, day)"});
    let test = json!({"command": "npm test", "description": "Run the tests"});
    let server = "export const server = serve(3000);\n".repeat(118);
    let mut lines = vec![
        uses("t1", "Grep", &search),
        gave("t1", "src/server.ts:4", &json!({})),
        uses("t2", "Read", &read("src/server.ts")),
        gave("t2", &server, &json!({"file": {"content": server}})),
        uses("t3", "Read", &read(EDIT)),
        gave(
            "t3",
            "export function forecast() {}",
            &json!({"file": {"numLines": 1}}),
        ),
    ];
    lines.extend(says(
        "The offset is read **once**, when the server starts, so it is wrong after a clock \
         change. I read it for each forecast instead.",
    ));
    lines.extend([
        uses("t4", "Edit", &edit),
        gave(
            "t4",
            "The file was updated",
            &json!({"filePath": EDIT, "structuredPatch": [{
                "oldStart": 41, "oldLines": 4, "newStart": 41, "newLines": 6,
                "lines": [" export function forecast(port: Port, day: Date) {",
                    "-  const offset = SERVER_OFFSET;",
                    "+  // Read for that day: it changes twice a year.",
                    "+  const offset = offsetOf(port.zone, day);",
                    "+  if (offset === null) return unknownZone(port);",
                    "   return tides(port, day, offset);", " }"]}]}),
        ),
        uses("t5", "Bash", &test),
        gave(
            "t5",
            "✓ tides at the spring change (3)\n✓ tides at the autumn change (3)\n\n42 passed",
            &json!({}),
        ),
    ]);
    lines.extend(says(
        "**What this does not repair**: the 214 forecasts already stored in `tides.db` keep the \
         old hour. They have to be converted too.",
    ));
    let rule = json!([{"type": "addRules", "behavior": "allow", "destination": "localSettings",
        "rules": [{"toolName": "Bash", "ruleContent": "npm run migrate:*"}]}]);
    lines.extend([
        uses("t6", "Bash", migrate),
        asks("t6", "Bash", migrate, &rule),
    ]);
    lines
}

impl Harness {
    /// The window on an agent that says what `files` have, asked for as a
    /// conversation, in a place whose files nobody said can be trusted.
    pub(super) fn on_a_conversation(files: &[(&str, Vec<Value>)]) -> Self {
        let mut harness = Self::start("read -r _");
        let agents = harness.connector.runtime_dir.path().join("agents");
        let start = json!({"type": "control_response", "response": {"subtype": "success",
            "request_id": "gypaete-1", "response": {
                "commands": [
                    {"name": "compact", "description": "Free up context by summing up",
                     "argumentHint": "<what to keep>"},
                    {"name": "review", "description": "Review a pull request"},
                    {"name": "simplify", "description": "Look for what can be simpler"}],
                "models": [
                    {"value": "opus", "resolvedModel": "claude-opus-5-6",
                     "displayName": "Opus", "description": "For complex work",
                     "supportedEffortLevels": ["low", "medium", "high"]},
                    {"value": "haiku", "resolvedModel": "claude-haiku-5-5",
                     "displayName": "Haiku", "description": "The fastest"}],
                "current_permission_mode": "default"}}});
        let applied = json!({"type": "control_response", "response": {"subtype": "success",
            "request_id": "gypaete-2",
            "response": {"applied": {"model": "claude-opus-5-6", "effort": "high"}}}});
        let stopped = json!({"type": "result", "subtype": "error_during_execution",
            "is_error": true, "num_turns": 1, "terminal_reason": "aborted_streaming"});
        let always = [("start", vec![start, applied]), ("stopped", vec![stopped])];
        for (name, lines) in always.iter().chain(files) {
            let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
            let path = agents.join("said").join(name);
            std::fs::create_dir_all(path.parent().expect("a directory")).expect("create it");
            std::fs::write(path, lines.concat()).expect("write it");
        }
        write_program(&agents.join("claude"), AGENT);
        harness.act(|window, w, cx| {
            window.list_agents(w, cx);
            window.set(|settings| settings.conversations = true, w, cx);
        });
        harness.wait_for_window("the agent is found", |window| {
            window.agents.iter().any(|agent| agent.installed)
        });
        harness.resize(1160., 720.);
        harness
    }

    pub(super) fn start_the_conversation(&mut self) {
        let program = self.connector.runtime_dir.path().join("agents/claude");
        let program = program.to_string_lossy().into_owned();
        self.act(move |window, w, cx| {
            for agent in &mut window.agents {
                if agent.name == "claude" {
                    agent.program.clone_from(&program);
                }
            }
            let runs = Runs::Agent {
                label: "Claude Code".to_owned(),
                program,
            };
            window.open_tab(&Place::default(), &runs, w, cx);
        });
    }

    /// Draws frames until a part of the window is there.
    pub(super) fn wait_for_part(&mut self, name: &str) {
        let deadline = Instant::now() + TIMEOUT;
        while self.act_for(|window| window.drawn.at(name)).is_none() {
            assert!(Instant::now() < deadline, "never drawn: {name}");
            std::thread::sleep(Duration::from_millis(10));
            self.draw();
        }
    }

    /// Draws frames until a part of the window is not there any more.
    pub(super) fn wait_without(&mut self, name: &str) {
        let deadline = Instant::now() + TIMEOUT;
        while self.act_for(|window| window.drawn.at(name)).is_some() {
            assert!(Instant::now() < deadline, "still drawn: {name}");
            std::thread::sleep(Duration::from_millis(10));
            self.draw();
        }
    }

    pub(super) fn talk(&mut self) -> Entity<TalkView> {
        let view = self.view();
        let talk = self.cx.update(|cx| view.read(cx).talk().cloned());
        talk.expect("the session is a conversation")
    }

    pub(super) fn written(&mut self) -> String {
        let talk = self.talk();
        self.cx.update(|cx| talk.read(cx).written(cx))
    }

    /// Waits until the agent is at rest, with so many rows on the page.
    fn wait_at_rest(&mut self, rows: usize) {
        let deadline = Instant::now() + TIMEOUT;
        let talk = self.talk();
        loop {
            self.draw();
            let now = self.cx.update(|cx| talk.read(cx).at_rest());
            if now == Some(rows) {
                return;
            }
            assert!(Instant::now() < deadline, "never at rest: {now:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What the agent was told, in one of its files.
    pub(super) fn told(&mut self, file: &str) -> Vec<Value> {
        let agents = self.connector.runtime_dir.path().join("agents");
        let told = std::fs::read_to_string(agents.join("said").join(file)).unwrap_or_default();
        let lines = told.lines().map(serde_json::from_str);
        lines.collect::<Result<_, _>>().expect("lines of JSON")
    }
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn an_agent_is_talked_to_without_its_terminal() {
    let migrate = json!({"command": "npm run migrate -- --all",
        "description": "Convert the stored forecasts"});
    let mut after = vec![gave("t6", "214 converted", &json!({}))];
    after.extend(says(
        "Done: a copy is in `tides.db.bak`, and the 214 forecasts are converted.",
    ));
    after.push(ends());
    let mut harness =
        Harness::on_a_conversation(&[("turn-1", first_turn(&migrate)), ("answered-1", after)]);
    harness.start_the_conversation();

    // Nobody said that the files there can be trusted.
    harness.wait_for_part("trust");
    show(&mut harness, "talk-trust", WIDE);
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.wait_at_rest(1);
    show(&mut harness, "talk-start", WIDE);

    // What is typed goes to the box, without a click on it.
    harness.press("T i d e s space a r e space o f f");
    assert_eq!(harness.written(), "Tides are off");
    harness.press("enter");
    assert_eq!(harness.written(), "");
    harness.wait_for_part("request");
    let told = harness.told("told");
    assert_eq!(told[0]["message"]["content"], "Tides are off");
    show(&mut harness, "talk-allow", WIDE_AND_NARROW);

    // No key allows it.
    harness.press("enter");
    harness.draw();
    assert!(harness.told("answers").is_empty());
    harness.click_on("allow");
    harness.wait_without("request");
    harness.wait_at_rest(9);
    let answer = &harness.told("answers")[0]["response"];
    assert_eq!(answer["request_id"], "t6");
    assert_eq!(answer["response"]["behavior"], "allow");
    show(&mut harness, "talk-done", WIDE_AND_NARROW);

    // The steps are unfolded, then what one of them did.
    harness.click_on("steps:6");
    harness.wait_for_part("step:6");
    harness.click_on("step:6");
    harness.click_on("step:7");
    harness.draw();
    // It works in no repository here.
    let changes = harness.act_for(|window| window.drawn.at("open-changes:6"));
    assert!(changes.is_none());
    show(&mut harness, "talk-change", WIDE);

    // Words are selected, and copied.
    let words = harness.part("words:5");
    let at = |x: f32, y: f32| point(words.left() + px(x), words.top() + px(y));
    harness.press_button_at(at(2., 10.));
    harness.drag_to(at(120., 10.));
    harness.release_button_at(at(120., 10.));
    harness.draw();
    harness.press("ctrl-c");
    let copied = harness.clipboard().unwrap_or_default();
    assert!(copied.starts_with("The offset"), "{copied}");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn a_clear_empties_the_page() {
    let mut said = Vec::from(says("The tides are repaired."));
    said.push(ends());
    let cleared = vec![
        json!({"type": "conversation_reset", "trigger": "clear"}),
        json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 0}),
    ];
    let mut harness = Harness::on_a_conversation(&[("turn-1", said), ("turn-2", cleared)]);
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("G o enter");
    harness.wait_at_rest(4);
    harness.press("/ c l e a r enter");
    harness.wait_at_rest(1);
    assert!(
        harness
            .act_for(|window| window.drawn.at("words:2"))
            .is_none()
    );
    show(&mut harness, "talk-cleared", WIDE);
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_is_written_while_it_works_waits_and_can_be_stopped() {
    let run = json!({"command": "npm test", "description": "Run the tests"});
    let mut turn = vec![uses("t1", "Bash", &run)];
    turn.extend(begins(
        "While the tests run: the forecasts already stored keep the old",
    ));
    let mut harness = Harness::on_a_conversation(&[("turn-1", turn)]);
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("G o enter");
    harness.wait_for_part("step:2");
    harness.wait_for_part("words:3");
    // While nothing is written, what the button does is to stop it.
    harness.wait_for_part("stop");

    let waits = harness
        .connector
        .runtime_dir
        .path()
        .join("agents/said/waits");
    std::fs::write(waits, "").expect("have it wait");
    harness.press("A n d space t h i s");
    harness.draw();
    harness.part("send");
    harness.press("enter");
    harness.wait_for_part("unread:0");
    show(&mut harness, "talk-working", WIDE_AND_NARROW);

    // The list of its commands, and of its models.
    harness.press("/");
    harness.wait_for_part("command:compact");
    show(&mut harness, "talk-commands", WIDE);
    harness.press("s i m tab");
    assert_eq!(harness.written(), "/simplify ");
    harness.press("ctrl-a backspace");
    harness.draw();
    harness.click_on("choose-model");
    harness.wait_for_part("model:0");
    show(&mut harness, "talk-models", WIDE);
    harness.click_on("choose-model");

    harness.press("escape");
    harness.wait_without("stop");
    show(&mut harness, "talk-stopped", WIDE);
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn its_questions_are_answered_with_a_click_or_in_words() {
    let asked = json!({"questions": [{"header": "Stored hours", "multiSelect": false,
        "question": "What should become of the forecasts already stored?",
        "options": [
            {"label": "Convert them", "description": "A copy is kept first."},
            {"label": "Leave them", "description": "They are right again in two weeks."}]}]});
    let turn = |id: &str| {
        vec![
            uses(id, "AskUserQuestion", &asked),
            asks(id, "AskUserQuestion", &asked, &json!([])),
        ]
    };
    let mut harness = Harness::on_a_conversation(&[
        ("turn-1", turn("q1")),
        ("answered-1", turn("q2")),
        ("answered-2", vec![ends()]),
    ]);
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("G o enter");
    harness.wait_for_part("choice:0:0");
    harness.click_on("choice:0:1");
    harness.click_on("choice:0:0");
    harness.draw();
    show(&mut harness, "talk-question", WIDE_AND_NARROW);
    harness.click_on("answer");
    harness.draw();
    let answers = |harness: &mut Harness, count: usize| {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            harness.draw();
            let answers = harness.told("answers");
            if answers.len() == count {
                let last = answers.last().expect("an answer").clone();
                return last["response"]["response"]["updatedInput"]["answers"].clone();
            }
            assert!(Instant::now() < deadline, "never answered");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let question = "What should become of the forecasts already stored?";
    assert_eq!(answers(&mut harness, 1)[question], "Convert them");

    harness.wait_for_part("choice:0:0");
    harness.press("N e i t h e r enter");
    assert_eq!(answers(&mut harness, 2)[question], "Neither");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn all_that_is_asked_can_be_read_before_it_is_allowed() {
    let fetch = json!({"url": "https://tides.example.org/ports/brest?hours=local",
        "prompt": "Which hours do they publish?"});
    let content = (1..=400).map(|line| format!("export const port{line} = {line};\n"));
    let write = json!({"file_path": "src/ports.ts", "content": content.collect::<String>()});
    let asked = |id: &str, tool: &str, input: &Value| {
        vec![uses(id, tool, input), asks(id, tool, input, &json!([]))]
    };
    let mut harness = Harness::on_a_conversation(&[
        ("turn-1", asked("f1", "WebFetch", &fetch)),
        ("answered-1", asked("w1", "Write", &write)),
        ("answered-2", vec![ends()]),
    ]);
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("G o enter");
    harness.wait_for_part("request");
    let is_cut = |harness: &mut Harness| harness.act_for(|window| window.drawn.at("all-asked"));
    assert!(is_cut(&mut harness).is_none(), "all of it is there");
    show(&mut harness, "talk-fetch", WIDE);
    harness.click_on("allow");

    // Not all of the file is there, which is said, and a click has it all.
    harness.wait_for_part("all-asked");
    show(&mut harness, "talk-long", WIDE_AND_NARROW);
    harness.click_on("all-asked");
    harness.wait_for_part("asked-whole");
    assert!(is_cut(&mut harness).is_none());
    let at = harness.middle_of_part("asked-whole");
    for _ in 0..20 {
        harness.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-3_000.))),
            ..ScrollEvent::default()
        }));
        harness.draw();
    }
    show(&mut harness, "talk-long-end", WIDE_AND_NARROW);
    harness.click_on("allow");
    harness.wait_at_rest(4);
    let answer = &harness.told("answers")[1]["response"]["response"];
    assert_eq!(answer["updatedInput"]["content"], write["content"]);
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn it_goes_on_in_its_terminal_and_back() {
    let mut turn: Vec<Value> = says("Hello.").to_vec();
    turn.push(ends());
    let mut harness = Harness::on_a_conversation(&[("turn-1", turn)]);
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("H i enter");
    harness.wait_at_rest(4);

    harness.click_on("switch");
    harness.wait_until("its terminal", |screen| {
        screen.text().contains("in its terminal")
    });
    assert!(harness.act_for(|window| window.drawn.at("write")).is_none());
    show(&mut harness, "talk-terminal", WIDE);

    // What was said before is there, and where it went on elsewhere.
    harness.click_on("switch");
    harness.wait_for_part("write");
    harness.wait_at_rest(5);
    show(&mut harness, "talk-back", WIDE);
}
