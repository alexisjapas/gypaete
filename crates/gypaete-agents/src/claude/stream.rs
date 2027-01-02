//! Claude Code without its terminal: `claude -p` with JSON lines both ways.
//!
//! Its documentation has the options and the lines of a conversation
//! (<https://code.claude.com/docs/en/headless>). The requests it makes and
//! takes besides, as the one to be allowed something, are those its own SDK
//! uses, and are documented nowhere: what is relied on here was observed with
//! Claude Code 2.1.358 (ADR 0072). So whatever is not known is passed over,
//! and a request that is not known is answered that it is not.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gypaete_proto::{
    AgentChoice, AgentCommand, AgentModel, AgentRequest, AskedChoice, AskedQuestion, AskedStep,
    BackgroundTask, ChangedLine, ChosenAnswer, EntryKind, Given, LineChange, Mode, NoticeKind,
    RequestAnswer, RequestKind, SaidByUser, Say, Step, StepChange, StepKind, StepState, TurnEnd,
    Usage, UsageLimit,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::LIMITS;
use crate::Agent;
use crate::thread::{Thread, now_ms};

/// The options that make Claude Code speak this way.
pub(super) const OPTIONS: &[&str] = &[
    "--print",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--include-partial-messages",
    "--verbose",
    "--permission-prompt-tool",
    "stdio",
];

/// How far it goes without asking: its own names, and words for them. That it
/// asks for nothing at all is not here, and is shown when it was started so.
const MODES: &[(&str, &str, &str)] = &[
    (
        "default",
        "Asks first",
        "before it changes a file or runs a command",
    ),
    (
        "acceptEdits",
        "Edits by itself",
        "and asks before it runs a command",
    ),
    ("plan", "Plans only", "it reads, and proposes a plan"),
    (
        "auto",
        "Decides by itself",
        "what is safe enough not to be asked",
    ),
];
const EDITS_BY_ITSELF: &str = "acceptEdits";
/// The mode it starts in when nobody chose one: in its terminal since
/// 2.1.283, and not without it, where it asks first
/// (<https://code.claude.com/docs/en/permission-modes>, read on 2027-01-02).
const USUAL_MODE: &str = "auto";
const ASKS_NOTHING: (&str, &str, &str) = (
    "bypassPermissions",
    "Asks nothing",
    "whatever it is about to do",
);

/// What the terminal of Claude Code answers for its user when they refuse.
/// Another wording is taken for what it is, a program that speaks, and the
/// model doubts it.
const REFUSED: &str = "The user doesn't want to proceed with this tool use. The tool use was \
     rejected (eg. if it was a file edit, the new_string was NOT written to the file).";
const REFUSED_STOP: &str =
    "STOP what you are doing and wait for the user to tell you how to proceed.";
const REFUSED_WITH_WORDS: &str = "To tell you how to proceed, the user said:";
/// What it is told of a step it gave up as something was said meanwhile.
const SKIPPED: &str = "[Tool call skipped";

/// The model of what Claude Code says by itself, as the answer to a command.
const NO_MODEL: &str = "<synthetic>";

/// The most of a step that is kept, in bytes: of what it is about, of all of
/// it, and of a line of a change.
const WHAT_LENGTH: usize = 240;
const DETAIL_LENGTH: usize = 16 << 10;
const LINE_LENGTH: usize = 400;
/// How much of the first message its title is made from.
const TITLE_FROM: usize = 2 << 10;

/// The most of something long that is taken along: the bytes of a text, the
/// lines of a change, and the bytes of one of them.
#[derive(Clone, Copy)]
struct Most {
    text: usize,
    lines: usize,
    line: usize,
}

/// What goes with a step, and with a request.
const AT_FIRST: Most = Most {
    text: DETAIL_LENGTH,
    lines: 120,
    line: LINE_LENGTH,
};
/// What is given of a request to who asks for all of it: more than an agent
/// writes at once, and less than what a message of ours can hold.
const WHOLE: Most = Most {
    text: 4 << 20,
    lines: 200_000,
    line: 4 << 20,
};

#[derive(Debug, Default)]
pub(crate) struct Stream {
    cwd: PathBuf,
    /// To be written to the program.
    lines: Vec<String>,
    usage: Option<Usage>,
    /// What the conversation is about, in a few words, until it is taken.
    title: Option<String>,
    /// It was asked for that already.
    titled: bool,
    /// The requests made to it that it has not answered.
    asked: HashMap<String, Asked>,
    last_request: u64,
    /// The entry of each use of a tool.
    steps: HashMap<String, u64>,
    /// The entry of the text that is being written.
    writing: Option<u64>,
    /// What it waits for the user for.
    waiting: Vec<Waiting>,
    /// What was said and it has not begun to read, by the name it has there.
    said: Vec<(String, SaidByUser)>,
    /// The use of a tool each task of the background is from.
    tasks: HashMap<String, String>,
    /// The uses of tools that were refused.
    refused: HashSet<String>,
    interrupted: bool,
    /// How far it goes without asking was chosen, or is not to be looked at
    /// again.
    mode_chosen: bool,
    /// What each name of a model stands for.
    models: Vec<(String, String)>,
    /// How much the model can hold, in tokens, and how much it does.
    window: u64,
    held: u64,
}

/// What a request made to the program was for.
#[derive(Debug)]
enum Asked {
    Abilities,
    Settings,
    Title,
    /// The mode it has in its terminal. Where that is not to be had, it
    /// stays in the one it is in, as its terminal does.
    UsualMode,
    /// Something the user wanted, in words.
    Wanted(&'static str),
}

/// A request of the program.
#[derive(Debug)]
struct Waiting {
    id: String,
    tool: String,
    tool_use: String,
    input: Value,
    /// The rules to add for it not to be asked again.
    always: Vec<Value>,
}

impl Stream {
    /// That of a program started in `cwd`. `mode_chosen` when it was started
    /// with how far it goes without asking.
    pub(crate) fn new(cwd: PathBuf, mode_chosen: bool) -> Self {
        Self {
            cwd,
            mode_chosen,
            ..Self::default()
        }
    }

    pub(crate) fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    pub(crate) fn take_usage(&mut self) -> Option<Usage> {
        self.usage.take()
    }

    pub(crate) fn take_title(&mut self) -> Option<String> {
        self.title.take()
    }

    // ------------------------------------------------ What is asked of it

    pub(crate) fn start(&mut self) {
        self.request(
            json!({"subtype": "initialize", "hooks": null}),
            Asked::Abilities,
        );
        self.ask_settings();
    }

    fn ask_settings(&mut self) {
        self.request(json!({"subtype": "get_settings"}), Asked::Settings);
    }

    fn write(&mut self, line: &Value) {
        self.lines.push(line.to_string());
    }

    fn request(&mut self, request: Value, why: Asked) {
        self.last_request += 1;
        let id = format!("gypaete-{}", self.last_request);
        self.write(&json!({"type": "control_request", "request_id": id, "request": request}));
        self.asked.insert(id, why);
    }

    pub(crate) fn say(&mut self, thread: &mut Thread, say: &Say) {
        let uuid = uuid(&say.key);
        // It was received already, and the client did not know.
        if self.said.iter().any(|(known, _)| *known == uuid)
            || !say.key.is_empty()
                && thread.all().any(
                    |entry| matches!(&entry.what, EntryKind::Said(said) if said.key == say.key),
                )
        {
            return;
        }
        let content = if say.pictures.is_empty() {
            json!(say.text)
        } else {
            let mut parts: Vec<Value> = say
                .pictures
                .iter()
                .map(|picture| {
                    json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": picture.media_type,
                            "data": base64(&picture.data),
                        },
                    })
                })
                .collect();
            if !say.text.is_empty() {
                parts.push(json!({"type": "text", "text": say.text}));
            }
            Value::Array(parts)
        };
        self.write(&json!({
            "type": "user",
            "message": {"role": "user", "content": content},
            "uuid": uuid,
        }));
        let said = SaidByUser {
            key: say.key.clone(),
            text: say.text.clone(),
            pictures: u32::try_from(say.pictures.len()).unwrap_or(u32::MAX),
        };
        thread.change_state(|state| state.unread.push(said.clone()));
        self.said.push((uuid, said));
    }

    pub(crate) fn take_back(&mut self, key: &str) -> bool {
        let Some((uuid, _)) = self.said.iter().find(|(_, said)| said.key == key) else {
            return false;
        };
        let request = json!({"subtype": "cancel_async_message", "message_uuid": uuid});
        self.request(request, Asked::Wanted("take a message back"));
        true
    }

    pub(crate) fn interrupt(&mut self) {
        self.interrupted = true;
        self.request(
            json!({"subtype": "interrupt"}),
            Asked::Wanted("stop the agent"),
        );
    }

    pub(crate) fn set_choice(&mut self, thread: &mut Thread, choice: &AgentChoice) {
        if !choice.model.is_empty() {
            self.request(
                json!({"subtype": "set_model", "model": choice.model}),
                Asked::Wanted("change the model"),
            );
        }
        if !choice.effort.is_empty() {
            self.request(
                json!({
                    "subtype": "apply_flag_settings",
                    "settings": {"effortLevel": choice.effort},
                }),
                Asked::Wanted("change the effort"),
            );
        }
        thread.change_state(|state| {
            if !choice.model.is_empty() {
                state.choice.model.clone_from(&choice.model);
            }
            if !choice.effort.is_empty() {
                state.choice.effort.clone_from(&choice.effort);
            }
        });
        // It says what came of it.
        self.ask_settings();
    }

    pub(crate) fn set_mode(&mut self, mode: &str) {
        self.mode_chosen = true;
        self.request(
            json!({"subtype": "set_permission_mode", "mode": mode}),
            Asked::Wanted("change what it does without asking"),
        );
    }

    pub(crate) fn stop_task(&mut self, id: &str) -> bool {
        let known = self.tasks.contains_key(id);
        if known {
            self.request(
                json!({"subtype": "stop_task", "task_id": id}),
                Asked::Wanted("stop what runs in the background"),
            );
        }
        known
    }

    pub(crate) fn answer(
        &mut self,
        thread: &mut Thread,
        id: &str,
        answer: &RequestAnswer,
    ) -> Result<(), &'static str> {
        let Some(index) = self.waiting.iter().position(|waiting| waiting.id == id) else {
            return Err("it is no longer asked");
        };
        let waiting = &self.waiting[index];
        let allow = |input: &Value, updates: &[Value]| {
            let mut allowed = json!({"behavior": "allow", "updatedInput": input});
            if !updates.is_empty() {
                allowed["updatedPermissions"] = json!(updates);
            }
            allowed
        };
        let answer = match answer {
            RequestAnswer::Allowed { always } => {
                let updates: &[Value] = if *always { &waiting.always } else { &[] };
                allow(&waiting.input, updates)
            }
            RequestAnswer::Refused(words) if words.trim().is_empty() => json!({
                "behavior": "deny",
                "message": format!("{REFUSED} {REFUSED_STOP}"),
                "interrupt": true,
            }),
            RequestAnswer::Refused(words) => json!({
                "behavior": "deny",
                "message": format!("{REFUSED} {REFUSED_WITH_WORDS}\n{words}"),
            }),
            RequestAnswer::Questions(answers) => {
                let mut input = waiting.input.clone();
                let questions = list(&waiting.input, "questions");
                let given: serde_json::Map<String, Value> = questions
                    .iter()
                    .zip(answers)
                    .filter_map(|(question, answer)| {
                        let answer = in_words(answer);
                        (!answer.is_empty())
                            .then(|| (text(question, "question").to_owned(), json!(answer)))
                    })
                    .collect();
                if let Some(input) = input.as_object_mut() {
                    input.insert("answers".to_owned(), Value::Object(given));
                }
                allow(&input, &[])
            }
            RequestAnswer::Unknown => return Err("this version does not know this answer"),
        };
        let waiting = self.waiting.remove(index);
        if answer["behavior"] == "deny" {
            self.refused.insert(waiting.tool_use);
            if answer["interrupt"] == true {
                self.interrupted = true;
            }
        }
        self.write(&json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": id, "response": answer},
        }));
        thread.change_state(|state| state.requests.retain(|request| request.id != id));
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn first_always(&self) -> Value {
        json!(self.waiting[0].always)
    }

    // ---------------------------------------------------- What it tells

    pub(crate) fn heard(&mut self, thread: &mut Thread, line: &[u8]) {
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            log::debug!("the agent printed a line that is not JSON");
            return;
        };
        match text(&line, "type") {
            "stream_event" => self.heard_event(thread, &line),
            "assistant" => self.heard_answer(thread, &line),
            "user" => self.heard_user(thread, &line),
            "system" => self.heard_system(thread, &line),
            "result" => self.heard_result(thread, &line),
            "command_lifecycle" => match text(&line, "state") {
                "started" | "completed" => self.read(thread, text(&line, "command_uuid")),
                "cancelled" => {
                    self.forget(thread, text(&line, "command_uuid"));
                }
                _ => {}
            },
            "control_request" => self.heard_request(thread, &line),
            "control_cancel_request" => {
                let id = text(&line, "request_id");
                self.waiting.retain(|waiting| waiting.id != id);
                thread.change_state(|state| state.requests.retain(|request| request.id != id));
            }
            "control_response" => self.heard_response(thread, &line["response"]),
            "rate_limit_event" => self.heard_limits(&line["rate_limit_info"]),
            "conversation_reset" => self.begin_again(thread),
            // Its kind alone: what it has may be of the user.
            kind => log::debug!("the agent said something of a kind that is not known: {kind}"),
        }
    }

    /// It has forgotten everything, as `/clear` has it do: the page is as
    /// empty as its terminal would be, and it is about nothing yet.
    fn begin_again(&mut self, thread: &mut Thread) {
        thread.empty();
        thread.change_state(|state| state.filled = 0);
        self.held = 0;
        self.writing = None;
        self.steps.clear();
        self.titled = false;
        self.title = Some(String::new());
        // One that is being made is of what was before.
        self.asked.retain(|_, asked| !matches!(asked, Asked::Title));
    }

    /// It has the mode of its terminal when neither its arguments nor its
    /// settings say another: `settings` are all of them, as it reads them.
    fn take_usual_mode(&mut self, thread: &Thread, settings: &Value) {
        if std::mem::replace(&mut self.mode_chosen, true) {
            return;
        }
        let in_settings = text(&settings["permissions"], "defaultMode");
        if thread.state().mode == MODES[0].0 && matches!(in_settings, "" | USUAL_MODE) {
            self.request(
                json!({"subtype": "set_permission_mode", "mode": USUAL_MODE}),
                Asked::UsualMode,
            );
        }
    }

    /// It has begun to read something that was said.
    fn read(&mut self, thread: &mut Thread, uuid: &str) {
        if let Some(said) = self.forget(thread, uuid) {
            self.close_text(thread);
            // Its terminal has one from the first message on, in the same
            // way. A command says nothing of what it is about.
            if !(self.titled || said.text.trim().is_empty() || said.text.starts_with('/')) {
                self.titled = true;
                self.request(
                    json!({
                        "subtype": "generate_session_title",
                        "description": start_of(&said.text, TITLE_FROM),
                        "persist": true,
                    }),
                    Asked::Title,
                );
            }
            thread.add(0, EntryKind::Said(said));
            begin_turn(thread);
        }
    }

    fn forget(&mut self, thread: &mut Thread, uuid: &str) -> Option<SaidByUser> {
        let index = self.said.iter().position(|(known, _)| known == uuid)?;
        let (_, said) = self.said.remove(index);
        let unread: Vec<SaidByUser> = self.said.iter().map(|(_, said)| said.clone()).collect();
        thread.change_state(|state| state.unread = unread);
        Some(said)
    }

    /// The pieces of an answer, as they are written. Those of the agents it
    /// starts are not told.
    fn heard_event(&mut self, thread: &mut Thread, line: &Value) {
        if !text(line, "parent_tool_use_id").is_empty() {
            return;
        }
        let event = &line["event"];
        match text(event, "type") {
            "message_start" => {
                self.close_text(thread);
                begin_turn(thread);
            }
            "content_block_start" => {
                self.close_text(thread);
                let block = &event["content_block"];
                if text(block, "type") == "tool_use" {
                    self.step(thread, 0, block);
                }
            }
            "content_block_delta" => {
                let more = text(&event["delta"], "text");
                if more.is_empty() {
                    return;
                }
                match self.writing {
                    Some(entry) => thread.write_on(entry, more),
                    None => {
                        let words = EntryKind::Words {
                            text: more.to_owned(),
                            open: true,
                        };
                        self.writing = Some(thread.add(0, words));
                    }
                }
            }
            "content_block_stop" => self.close_text(thread),
            _ => {}
        }
    }

    fn close_text(&mut self, thread: &mut Thread) {
        if let Some(entry) = self.writing.take() {
            thread.change(entry, |what| {
                if let EntryKind::Words { open, .. } = what {
                    *open = false;
                }
            });
        }
    }

    /// A whole piece of an answer, which comes after it was written.
    fn heard_answer(&mut self, thread: &mut Thread, line: &Value) {
        let message = &line["message"];
        let by_itself = text(message, "model") == NO_MODEL;
        let parent = text(line, "parent_tool_use_id");
        let within = self.steps.get(parent).copied().unwrap_or(0);
        for block in list(message, "content") {
            match text(block, "type") {
                "text" => {
                    let said = text(block, "text");
                    if let Some(entry) = self.writing.take_if(|_| parent.is_empty()) {
                        thread.change(entry, |what| {
                            *what = EntryKind::Words {
                                text: said.to_owned(),
                                open: false,
                            };
                        });
                    } else if !(said.trim().is_empty()
                        // Why a turn fails is said again as it ends.
                        || by_itself && line.get("error").is_some_and(|error| !error.is_null()))
                    {
                        thread.add(
                            within,
                            EntryKind::Words {
                                text: said.to_owned(),
                                open: false,
                            },
                        );
                    }
                }
                "tool_use" => self.step(thread, within, block),
                _ => {}
            }
        }
        if !by_itself && parent.is_empty() {
            let usage = &message["usage"];
            self.held = [
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|name| usage.get(*name)?.as_u64())
            .sum();
        }
    }

    /// Adds the use of a tool, or completes it once it is known whole.
    fn step(&mut self, thread: &mut Thread, within: u64, block: &Value) {
        let id = text(block, "id");
        if id.is_empty() {
            return;
        }
        let step = Step {
            state: StepState::Running,
            ..step(text(block, "name"), &block["input"], &self.cwd)
        };
        match self.steps.get(id) {
            Some(entry) => thread.change(*entry, |what| {
                if let EntryKind::Step(known) = what
                    && known.state == StepState::Running
                {
                    *known = step;
                }
            }),
            None => {
                let entry = thread.add(within, EntryKind::Step(step));
                self.steps.insert(id.to_owned(), entry);
            }
        }
    }

    /// What the tools gave comes as said by the user, and so does what was
    /// said, once it is read.
    fn heard_user(&mut self, thread: &mut Thread, line: &Value) {
        if line["isReplay"] == true {
            self.read(thread, text(line, "uuid"));
            return;
        }
        for block in list(&line["message"], "content") {
            if text(block, "type") == "tool_result" {
                self.gave(thread, block, &line["tool_use_result"]);
            }
        }
    }

    fn gave(&mut self, thread: &mut Thread, block: &Value, result: &Value) {
        let tool_use = text(block, "tool_use_id");
        let Some(&entry) = self.steps.get(tool_use) else {
            return;
        };
        let Some(EntryKind::Step(step)) = thread.get(entry) else {
            return;
        };
        let (kind, tool) = (step.kind, step.tool.clone());
        let failed = block["is_error"] == true;
        let goes_on = !failed
            && (self.tasks.values().any(|of| of == tool_use)
                || !text(result, "backgroundTaskId").is_empty());
        let skipped = failed && what_it_gave(block, result).starts_with(SKIPPED);
        let state = if self.refused.remove(tool_use) || failed && self.interrupted || skipped {
            StepState::Refused
        } else if failed {
            StepState::Failed
        } else if goes_on {
            StepState::Left
        } else {
            StepState::Done
        };
        let change = (!failed).then(|| change_made(result, &self.cwd)).flatten();
        let output = match (state, kind) {
            // It says what the program is told, not what was done.
            (StepState::Refused | StepState::Left, _) => String::new(),
            (StepState::Done, StepKind::Change) => String::new(),
            // How much of it, and not the file itself.
            (StepState::Done, StepKind::Read) => lines_read(&result["file"]),
            _ if tool == "AskUserQuestion" => answers(result),
            _ => what_it_gave(block, result),
        };
        thread.change(entry, |what| {
            if let EntryKind::Step(step) = what {
                step.state = state;
                step.ended_unix_ms = now_ms();
                if change.is_some() {
                    step.change = change;
                }
            }
        });
        thread.give_output(entry, &output);
    }

    fn heard_system(&mut self, thread: &mut Thread, line: &Value) {
        match text(line, "subtype") {
            "init" => {
                let (model, mode) = (text(line, "model"), text(line, "permissionMode"));
                self.runs_on(thread, model);
                thread.change_state(|state| {
                    mode.clone_into(&mut state.mode);
                    state.ready = true;
                });
                know_mode(thread, mode);
                // Those that only its terminal has.
                let without: Vec<&str> = list(line, "terminal_slash_commands")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                thread.change_abilities(|abilities| {
                    abilities
                        .commands
                        .retain(|command| !without.contains(&command.name.as_str()));
                });
                begin_turn(thread);
            }
            "status" => {
                let mode = text(line, "permissionMode");
                if !mode.is_empty() {
                    thread.change_state(|state| mode.clone_into(&mut state.mode));
                    know_mode(thread, mode);
                }
            }
            "compact_boundary" => {
                thread.add(
                    0,
                    EntryKind::Notice {
                        kind: NoticeKind::SummedUp,
                        words: String::new(),
                    },
                );
                let left = line.pointer("/compact_metadata/post_tokens");
                self.held = left.and_then(Value::as_u64).unwrap_or(0);
                self.fill(thread);
            }
            "permission_denied" => {
                let tool_use = text(line, "tool_use_id").to_owned();
                self.refused.insert(tool_use);
            }
            "task_started" => {
                let (task, tool_use) = (text(line, "task_id"), text(line, "tool_use_id"));
                self.tasks.insert(task.to_owned(), tool_use.to_owned());
                let entry = self.steps.get(tool_use).copied().unwrap_or(0);
                thread.change_state(|state| {
                    for known in &mut state.background {
                        if known.id == task {
                            known.entry = entry;
                        }
                    }
                });
            }
            "task_notification" => self.task_ended(thread, line),
            "background_tasks_changed" => {
                let tasks: Vec<BackgroundTask> = list(line, "tasks")
                    .iter()
                    .map(|task| {
                        let id = text(task, "task_id");
                        let entry = self.tasks.get(id).and_then(|of| self.steps.get(of));
                        BackgroundTask {
                            id: id.to_owned(),
                            what: start_of(text(task, "description"), WHAT_LENGTH),
                            started_unix_ms: task["start_time"].as_u64().unwrap_or(0),
                            agent: text(task, "task_type").ends_with("agent"),
                            entry: entry.copied().unwrap_or(0),
                        }
                    })
                    .collect();
                // It can be told of before it is told that it started.
                for task in &tasks {
                    self.tasks.entry(task.id.clone()).or_default();
                }
                thread.change_state(|state| state.background = tasks);
            }
            _ => {}
        }
    }

    fn task_ended(&mut self, thread: &mut Thread, line: &Value) {
        let Some(tool_use) = self.tasks.remove(text(line, "task_id")) else {
            return;
        };
        let Some(&entry) = self.steps.get(&tool_use) else {
            return;
        };
        let state = match text(line, "status") {
            "completed" => StepState::Done,
            "failed" => StepState::Failed,
            _ => StepState::Refused,
        };
        thread.change(entry, |what| {
            if let EntryKind::Step(step) = what
                && step.state == StepState::Left
            {
                step.state = state;
                step.ended_unix_ms = now_ms();
            }
        });
    }

    /// A turn has ended.
    fn heard_result(&mut self, thread: &mut Thread, line: &Value) {
        self.close_text(thread);
        let window = line["modelUsage"]
            .as_object()
            .into_iter()
            .flat_map(|models| models.values())
            .filter_map(|model| model["contextWindow"].as_u64())
            .max();
        self.window = window.unwrap_or(self.window);
        self.fill(thread);

        let interrupted = text(line, "terminal_reason").starts_with("aborted");
        let failed = line["is_error"] == true;
        // A command that the program did by itself is no turn of the agent.
        let by_itself = line["num_turns"] == 0 && !failed;
        if by_itself {
            thread.settle(false);
            thread.change_state(|state| state.turn_unix_ms = 0);
            self.ask_settings();
        } else if interrupted {
            thread.end_turn(TurnEnd::Interrupted, "");
        } else if failed {
            let errors = list(line, "errors").iter().filter_map(Value::as_str);
            let why = match text(line, "result") {
                "" => errors.collect::<Vec<_>>().join("\n"),
                why => why.to_owned(),
            };
            thread.end_turn(TurnEnd::Failed, &start_of(&why, DETAIL_LENGTH));
        } else {
            thread.end_turn(TurnEnd::Done, "");
        }
        self.interrupted = false;
        self.refused.clear();
        // Nothing more is told of a use of a tool, but for those that go on.
        let tasks = &self.tasks;
        self.steps
            .retain(|tool_use, _| tasks.values().any(|of| of == tool_use));
    }

    fn fill(&self, thread: &mut Thread) {
        if self.window != 0 && self.held != 0 {
            let filled = (self.held * 100).div_ceil(self.window).min(100);
            thread.change_state(|state| state.filled = u32::try_from(filled).unwrap_or(100));
        }
    }

    /// Something it cannot go on without.
    fn heard_request(&mut self, thread: &mut Thread, line: &Value) {
        let id = text(line, "request_id");
        let request = &line["request"];
        if text(request, "subtype") != "can_use_tool" {
            self.write(&json!({
                "type": "control_response",
                "response": {
                    "subtype": "error",
                    "request_id": id,
                    "error": "Gypaete does not know this request",
                },
            }));
            return;
        }
        let tool = text(request, "tool_name");
        let tool_use = text(request, "tool_use_id");
        let input = &request["input"];
        let (what, always) = match tool {
            "AskUserQuestion" => (RequestKind::Questions(questions(input)), Vec::new()),
            "ExitPlanMode" => (
                RequestKind::Plan(plan(input)),
                // What it is to do once the plan is agreed on.
                vec![json!({
                    "type": "setMode",
                    "mode": EDITS_BY_ITSELF,
                    "destination": "session",
                })],
            ),
            _ => {
                let (words, always) = from_then_on(list(request, "permission_suggestions"));
                let asked = AskedStep {
                    why: why(request, input),
                    always: words,
                    ..asked_step(tool, input, &self.cwd, AT_FIRST)
                };
                (RequestKind::Step(Box::new(asked)), always)
            }
        };
        let step = self.steps.get(tool_use);
        let (entry, within) = step
            .and_then(|entry| thread.all().find(|known| known.id == *entry))
            .map_or((0, 0), |entry| (entry.id, entry.within));
        self.waiting.push(Waiting {
            id: id.to_owned(),
            tool: tool.to_owned(),
            tool_use: tool_use.to_owned(),
            input: input.clone(),
            always,
        });
        let request = AgentRequest {
            id: id.to_owned(),
            within,
            entry,
            what,
        };
        thread.change_state(|state| state.requests.push(request));
    }

    /// All of the step a request is about, and not only how it starts.
    pub(crate) fn whole(&self, thread: &Thread, id: &str) -> Option<AskedStep> {
        let waiting = self.waiting.iter().find(|waiting| waiting.id == id)?;
        let mut requests = thread.state().requests.iter();
        let RequestKind::Step(asked) = &requests.find(|request| request.id == id)?.what else {
            return None;
        };
        Some(AskedStep {
            why: asked.why.clone(),
            always: asked.always.clone(),
            ..asked_step(&waiting.tool, &waiting.input, &self.cwd, WHOLE)
        })
    }

    /// The answer to a request made to it.
    fn heard_response(&mut self, thread: &mut Thread, response: &Value) {
        let Some(asked) = self.asked.remove(text(response, "request_id")) else {
            return;
        };
        if text(response, "subtype") == "error" {
            if let Asked::Wanted(what) = asked {
                let words = format!("Could not {what}: {}", text(response, "error"));
                let kind = NoticeKind::Other;
                thread.add(0, EntryKind::Notice { kind, words });
            }
            return;
        }
        let answer = &response["response"];
        match asked {
            Asked::Abilities => self.can(thread, answer),
            Asked::Settings => {
                let applied = &answer["applied"];
                self.runs_on(thread, text(applied, "model"));
                let effort = text(applied, "effort");
                if !effort.is_empty() {
                    thread.change_state(|state| effort.clone_into(&mut state.choice.effort));
                }
                self.take_usual_mode(thread, &answer["effective"]);
            }
            Asked::Title => {
                let title = text(answer, "title").trim();
                self.title = (!title.is_empty()).then(|| title.to_owned());
            }
            Asked::UsualMode | Asked::Wanted(_) => {}
        }
    }

    fn can(&mut self, thread: &mut Thread, answer: &Value) {
        let models = list(answer, "models");
        self.models = models
            .iter()
            // The one that stands for whichever is the usual one.
            .filter(|model| text(model, "value") != "default")
            .map(|model| {
                let (name, full) = (text(model, "value"), text(model, "resolvedModel"));
                (full.to_owned(), name.to_owned())
            })
            .collect();
        let models: Vec<AgentModel> = models
            .iter()
            .filter(|model| text(model, "value") != "default")
            .map(|model| AgentModel {
                name: text(model, "value").to_owned(),
                label: text(model, "displayName").to_owned(),
                about: text(model, "description").to_owned(),
                efforts: list(model, "supportedEffortLevels")
                    .iter()
                    .filter_map(|effort| Some(effort.as_str()?.to_owned()))
                    .collect(),
                usual_effort: String::new(),
            })
            .collect();
        let commands: Vec<AgentCommand> = list(answer, "commands")
            .iter()
            // Those that start so are not meant for a person.
            .filter(|command| !text(command, "name").starts_with("__"))
            .map(|command| AgentCommand {
                name: text(command, "name").to_owned(),
                about: start_of(text(command, "description"), WHAT_LENGTH),
                takes: text(command, "argumentHint").to_owned(),
            })
            .collect();
        thread.change_abilities(|abilities| {
            abilities.models = models;
            abilities.commands = commands;
            abilities.modes = MODES.iter().copied().map(mode).collect();
        });
        let mode = text(answer, "current_permission_mode");
        if !mode.is_empty() {
            know_mode(thread, mode);
        }
        thread.change_state(|state| {
            state.ready = true;
            if !mode.is_empty() {
                mode.clone_into(&mut state.mode);
            }
        });
    }

    /// Notes the model that runs, by the name it is chosen by.
    fn runs_on(&self, thread: &mut Thread, model: &str) {
        if model.is_empty() {
            return;
        }
        let known = |name: &str| {
            self.models
                .iter()
                .any(|(full, known)| known == name && full == model)
        };
        if known(&thread.state().choice.model) {
            return;
        }
        let name = self
            .models
            .iter()
            .find(|(full, _)| full == model)
            .map_or(model, |(_, name)| name);
        thread.change_state(|state| name.clone_into(&mut state.choice.model));
    }

    fn heard_limits(&mut self, info: &Value) {
        let limits: Vec<UsageLimit> = LIMITS
            .iter()
            .filter_map(|(name, minutes)| {
                let limit = info.get("unifiedWindows")?.get(name)?;
                Some(UsageLimit {
                    minutes: *minutes,
                    used_percent: limit.get("utilization")?.as_f64()? * 100.,
                    resets_at: limit.get("resetsAt").and_then(Value::as_i64).unwrap_or(0),
                })
            })
            .collect();
        if !limits.is_empty() {
            self.usage = Some(Usage {
                agent: Agent::Claude.name().to_owned(),
                limits,
                // It says so each time it hears of them, and only then.
                mark: now_ms().to_string(),
                told_at: 0,
            });
        }
    }
}

fn begin_turn(thread: &mut Thread) {
    if thread.state().turn_unix_ms == 0 {
        thread.change_state(|state| state.turn_unix_ms = now_ms());
    }
}

fn mode((name, label, about): (&str, &str, &str)) -> Mode {
    Mode {
        name: name.to_owned(),
        label: label.to_owned(),
        about: about.to_owned(),
    }
}

/// A mode that is not proposed is listed once it is the one it is in.
fn know_mode(thread: &mut Thread, name: &str) {
    thread.change_abilities(|abilities| {
        if !abilities.modes.is_empty() && abilities.modes.iter().all(|mode| mode.name != name) {
            abilities.modes.push(if name == ASKS_NOTHING.0 {
                mode(ASKS_NOTHING)
            } else {
                mode((name, name, ""))
            });
        }
    });
}

// ------------------------------------------------------- The uses of tools

/// How much of a file was read: "118 lines". Claude Code counts one more when
/// the last one ends, as they all do.
fn lines_read(file: &Value) -> String {
    let counted = file["numLines"].as_u64();
    let lines = match file["content"].as_str() {
        Some(content) => Some(content.lines().count() as u64),
        None => counted,
    };
    match lines {
        Some(1) => "1 line".to_owned(),
        Some(lines) => format!("{lines} lines"),
        None => String::new(),
    }
}

/// What the use of a tool is, before it is known how it went.
fn step(tool: &str, input: &Value, cwd: &Path) -> Step {
    let file = |name: &str| relative(text(input, name), cwd);
    let first_line = |full: &str| {
        let line = full.lines().find(|line| !line.trim().is_empty());
        start_of(line.unwrap_or("").trim(), WHAT_LENGTH)
    };
    let (kind, what, detail) = match tool {
        "Read" => (StepKind::Read, file("file_path"), ""),
        "Edit" | "MultiEdit" | "Write" => (StepKind::Change, file("file_path"), ""),
        "NotebookEdit" => (StepKind::Change, file("notebook_path"), ""),
        "Bash" => {
            let command = text(input, "command");
            (
                StepKind::Command,
                without_our_path(&first_line(command)),
                command,
            )
        }
        "Grep" | "Glob" => (
            StepKind::Search,
            first_line(text(input, "pattern")),
            text(input, "path"),
        ),
        "LS" | "LSP" => (StepKind::Search, file("path"), ""),
        "WebSearch" => (StepKind::Web, first_line(text(input, "query")), ""),
        "WebFetch" => (
            StepKind::Web,
            first_line(text(input, "url")),
            text(input, "prompt"),
        ),
        "Agent" | "Task" => (
            StepKind::Agent,
            first_line(text(input, "description")),
            text(input, "prompt"),
        ),
        "Skill" => (StepKind::Other, first_line(text(input, "skill")), ""),
        "ExitPlanMode" => (StepKind::Other, "A plan".to_owned(), text(input, "plan")),
        "AskUserQuestion" => {
            let asked: Vec<&str> = list(input, "questions")
                .iter()
                .map(|question| text(question, "question"))
                .collect();
            (StepKind::Ask, first_line(&asked.join(" ")), "")
        }
        _ => {
            let given = input
                .as_object()
                .filter(|given| !given.is_empty())
                .map(|_| format!("{input:#}"))
                .unwrap_or_default();
            let what = ["description", "subject", "query", "name"]
                .iter()
                .map(|name| text(input, name))
                .find(|what| !what.is_empty())
                .unwrap_or("");
            return Step {
                kind: StepKind::Other,
                what: first_line(what),
                detail: start_of(&given, DETAIL_LENGTH),
                tool: tool.to_owned(),
                ..Step::default()
            };
        }
    };
    Step {
        kind,
        detail: if detail == what {
            String::new()
        } else {
            start_of(detail, DETAIL_LENGTH)
        },
        what,
        tool: tool.to_owned(),
        ..Step::default()
    }
}

/// What the user is asked to allow. All that is given to the tool is there,
/// whatever it is, or is counted as left out.
fn asked_step(tool: &str, input: &Value, cwd: &Path, most: Most) -> AskedStep {
    // What says best what it does, and what the change has.
    let (main, in_change): (&str, &[&str]) = match tool {
        "Edit" => ("file_path", &["old_string", "new_string"]),
        "MultiEdit" => ("file_path", &["edits"]),
        "Write" => ("file_path", &["content"]),
        "NotebookEdit" => ("notebook_path", &[]),
        "Read" => ("file_path", &[]),
        "Bash" => ("command", &[]),
        "Grep" | "Glob" => ("pattern", &[]),
        "LS" => ("path", &[]),
        "WebSearch" => ("query", &[]),
        "WebFetch" => ("url", &[]),
        "Agent" | "Task" => ("description", &[]),
        "Skill" => ("skill", &[]),
        _ => ("", &[]),
    };
    let mut left = 0;
    let mut start_of = |whole: &str| {
        let end = whole.floor_char_boundary(most.text);
        left += whole[end..].lines().count() as u64;
        whole[..end].to_owned()
    };
    let said = step(tool, input, cwd);
    let whole = text(input, main);
    let what = if main.ends_with("_path") || main.is_empty() {
        relative(whole, cwd)
    } else {
        said.what
    };
    let detail = if main.ends_with("_path") || whole == what {
        String::new()
    } else {
        start_of(whole)
    };
    // Why it is asked says what a command is for.
    let is_said = |name: &str| {
        name == main
            || in_change.contains(&name)
            || (tool == "Bash" && name == "description" && text(input, name).len() <= WHAT_LENGTH)
    };
    let given = input.as_object().into_iter().flatten();
    let given = given.filter(|(name, value)| !is_said(name) && !value.is_null() && *value != "");
    let given: Vec<Given> = given
        .map(|(name, value)| Given {
            name: name.clone(),
            value: match value {
                Value::String(value) => start_of(value),
                other => start_of(&format!("{other:#}")),
            },
        })
        .collect();
    let change = change_wanted(tool, input, cwd, most);
    if let Some((_, lines)) = &change {
        left += lines;
    }
    AskedStep {
        step: Step {
            what,
            detail,
            change: change.map(|(change, _)| change),
            ..said
        },
        given,
        left,
        ..AskedStep::default()
    }
}

/// The plan to approve, with whatever else would be approved with it.
fn plan(input: &Value) -> String {
    let besides = input.as_object().into_iter().flatten();
    let besides = besides.filter(|(name, value)| {
        !["plan", "planFilePath"].contains(&name.as_str()) && !value.is_null() && **value != ""
    });
    let mut plan = text(input, "plan").to_owned();
    for (name, value) in besides {
        plan.push_str(&format!("\n\n**{name}**\n\n```\n{value:#}\n```"));
    }
    plan
}

/// A command line without where Gypaete is installed: its agents are told of
/// its commands by their whole path, which hides what they do.
fn without_our_path(command: &str) -> String {
    let words = command.split(' ').map(|word| match word.rsplit_once('/') {
        Some((path, "gypaete")) if path.starts_with('/') => "gypaete",
        _ => word,
    });
    words.collect::<Vec<_>>().join(" ")
}

/// A file as it is called from where the agent works.
fn relative(path: &str, cwd: &Path) -> String {
    Path::new(path)
        .strip_prefix(cwd)
        .ok()
        .and_then(Path::to_str)
        .filter(|inside| !inside.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// The lines of a change, the first of which are kept.
struct Lines {
    most: Most,
    kept: Vec<ChangedLine>,
    /// How many are not kept, or not whole.
    left: u64,
    more: bool,
    added: u64,
    removed: u64,
}

impl Lines {
    fn new(most: Most) -> Self {
        Self {
            most,
            kept: Vec::new(),
            left: 0,
            more: false,
            added: 0,
            removed: 0,
        }
    }

    fn add(&mut self, kind: LineChange, old: u32, new: u32, line: &str) {
        match kind {
            LineChange::Added => self.added += 1,
            LineChange::Removed => self.removed += 1,
            _ => {}
        }
        if self.kept.len() == self.most.lines {
            self.more = true;
            self.left += 1;
            return;
        }
        let end = line.floor_char_boundary(self.most.line);
        self.left += u64::from(end < line.len());
        self.kept.push(ChangedLine {
            kind,
            old,
            new,
            text: line[..end].to_owned(),
            cut: end < line.len(),
        });
    }

    /// Lines that are all added or all removed, from the first one on when
    /// it is known that they are there.
    fn add_all(&mut self, kind: LineChange, text: &str, from: Option<u32>) {
        for (index, line) in (0..).zip(text.lines()) {
            let number = from.map_or(0, |from: u32| from + index);
            match kind {
                LineChange::Removed => self.add(kind, number, 0, line),
                _ => self.add(kind, 0, number, line),
            }
        }
    }

    fn of(self, path: String, created: bool) -> StepChange {
        StepChange {
            path,
            added: self.added,
            removed: self.removed,
            lines: self.kept,
            more: self.more,
            created,
        }
    }
}

/// What the use of a tool changed in a file, as it says it once it is done.
fn change_made(result: &Value, cwd: &Path) -> Option<StepChange> {
    let hunks = result.get("structuredPatch")?.as_array()?;
    let path = relative(text(result, "filePath"), cwd);
    let created = text(result, "type") == "create";
    let mut lines = Lines::new(AT_FIRST);
    if created {
        lines.add_all(LineChange::Added, text(result, "content"), Some(1));
    }
    let number =
        |hunk: &Value, name: &str| u32::try_from(hunk[name].as_u64().unwrap_or(0)).unwrap_or(0);
    for hunk in hunks {
        let (mut old, mut new) = (number(hunk, "oldStart"), number(hunk, "newStart"));
        if old > 1 {
            lines.add(LineChange::Hunk, old, new, "");
        }
        for line in list(hunk, "lines").iter().filter_map(Value::as_str) {
            let Some(mark) = line.chars().next() else {
                continue;
            };
            let rest = &line[mark.len_utf8()..];
            match mark {
                '+' => {
                    lines.add(LineChange::Added, 0, new, rest);
                    new += 1;
                }
                '-' => {
                    lines.add(LineChange::Removed, old, 0, rest);
                    old += 1;
                }
                '\\' => lines.add(LineChange::Note, 0, 0, rest.trim_start()),
                _ => {
                    lines.add(LineChange::Context, old, new, rest);
                    old += 1;
                    new += 1;
                }
            }
        }
    }
    Some(lines.of(path, created))
}

/// What the use of a tool is about to change, as far as what it is given
/// says it: where the lines are in the file is not known. Beside it, how many
/// of its lines are left out, or not whole.
fn change_wanted(tool: &str, input: &Value, cwd: &Path, most: Most) -> Option<(StepChange, u64)> {
    let path = relative(text(input, "file_path"), cwd);
    let mut lines = Lines::new(most);
    let edits = match tool {
        "Edit" => std::slice::from_ref(input),
        _ => list(input, "edits"),
    };
    for edit in edits {
        if tool == "MultiEdit" && edit["replace_all"] == true {
            lines.add(LineChange::Note, 0, 0, "replace_all: true");
        }
        lines.add_all(LineChange::Removed, text(edit, "old_string"), None);
        lines.add_all(LineChange::Added, text(edit, "new_string"), None);
    }
    match tool {
        "Edit" | "MultiEdit" => {}
        "Write" => lines.add_all(LineChange::Added, text(input, "content"), Some(1)),
        _ => return None,
    }
    let left = lines.left;
    Some((lines.of(path, false), left))
}

/// What the use of a tool gave, as its user would have seen it.
fn what_it_gave(block: &Value, result: &Value) -> String {
    // A command, whose two outputs are told apart.
    if let Some(out) = result.get("stdout").and_then(Value::as_str) {
        let errors = text(result, "stderr");
        return match (out.trim().is_empty(), errors.trim().is_empty()) {
            (_, true) => out.to_owned(),
            (true, false) => errors.to_owned(),
            (false, false) => format!("{}\n{errors}", out.trim_end()),
        };
    }
    let of = |content: &Value| match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let texts: Vec<&str> = parts
                .iter()
                .filter(|part| text(part, "type") == "text")
                .map(|part| text(part, "text"))
                .collect();
            texts.join("\n")
        }
        _ => String::new(),
    };
    // What an agent it started says, without what Claude Code adds to it.
    let told = of(&result["content"]);
    let told = if told.is_empty() {
        of(&block["content"])
    } else {
        told
    };
    let told = told.trim();
    told.strip_prefix("<tool_use_error>")
        .and_then(|told| told.strip_suffix("</tool_use_error>"))
        .unwrap_or(told)
        .to_owned()
}

/// What the user answered to its questions.
fn answers(result: &Value) -> String {
    let Some(answers) = result["answers"].as_object() else {
        return String::new();
    };
    let answers: Vec<String> = answers
        .iter()
        .filter_map(|(question, answer)| Some(format!("{question} {}", answer.as_str()?)))
        .collect();
    answers.join("\n")
}

fn questions(input: &Value) -> Vec<AskedQuestion> {
    list(input, "questions")
        .iter()
        .map(|question| AskedQuestion {
            title: text(question, "header").to_owned(),
            question: text(question, "question").to_owned(),
            choices: list(question, "options")
                .iter()
                .map(|choice| AskedChoice {
                    label: text(choice, "label").to_owned(),
                    about: text(choice, "description").to_owned(),
                })
                .collect(),
            several: question["multiSelect"] == true,
        })
        .collect()
}

fn in_words(answer: &ChosenAnswer) -> String {
    let words = answer.words.trim();
    let mut parts: Vec<&str> = answer.chosen.iter().map(String::as_str).collect();
    if !words.is_empty() {
        parts.push(words);
    }
    parts.join(", ")
}

/// What the agent says a command is for, and why it is asked at all.
fn why(request: &Value, input: &Value) -> String {
    let reason = text(request, "decision_reason");
    let said = text(input, "description");
    start_of(if said.is_empty() { reason } else { said }, WHAT_LENGTH)
}

/// What can be allowed from then on, of what Claude Code proposes: in words,
/// and as it is to be given back. It can propose more than what it says of
/// one step, as to ask no more for any change; only the nearest is taken, for
/// the words to say all that is allowed.
fn from_then_on(proposed: &[Value]) -> (String, Vec<Value>) {
    let rules = proposed
        .iter()
        .find(|update| text(update, "type") == "addRules");
    if let Some(update) = rules {
        let rules: Vec<String> = list(update, "rules")
            .iter()
            .map(
                |rule| match (text(rule, "toolName"), text(rule, "ruleContent")) {
                    ("Bash", command) if !command.is_empty() => command.to_owned(),
                    (tool, "") => tool.to_owned(),
                    // Claude Code writes a path from the root with two.
                    (tool, content) => format!("{tool} {}", content.replacen("//", "/", 1)),
                },
            )
            .collect();
        return (rules.join(", "), vec![update.clone()]);
    }
    let edits = proposed.iter().find(|update| {
        text(update, "type") == "setMode" && text(update, "mode") == EDITS_BY_ITSELF
    });
    match edits {
        Some(update) => (
            "every change to a file, in this conversation".to_owned(),
            vec![update.clone()],
        ),
        None => (String::new(), Vec::new()),
    }
}

// --------------------------------------------------------------- Plain JSON

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn start_of(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    format!("{}…", &text[..text.floor_char_boundary(most)])
}

/// The name of a message for Claude Code, which takes nothing but a UUID.
/// The same key always gives the same one.
fn uuid(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut bytes: [u8; 16] = std::array::from_fn(|index| digest[index]);
    // One that is made from a name, in the words of RFC 9562.
    bytes[6] = bytes[6] & 0x0f | 0x80;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let at = |index: usize| u32::from(group.get(index).copied().unwrap_or(0));
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        for index in 0..4 {
            text.push(if index > group.len() {
                '='
            } else {
                let letter = bits >> (18 - 6 * index) & 0x3f;
                char::from(LETTERS[letter as usize])
            });
        }
    }
    text
}

#[cfg(test)]
mod tests;
