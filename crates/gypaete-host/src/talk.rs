//! The program of an agent that runs without its terminal (ADR 0072), and
//! the conversation with it.
//!
//! The program reads and writes lines through pipes. What it says goes to a
//! [`Conversation`], which every client reads from; what it prints besides,
//! as the script that sets a worktree up does, goes to a terminal that
//! nothing else is shown in.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::time::Duration;

use gypaete_agents::Conversation;
use gypaete_proto::{
    ConversationReply, ConversationRequest, Exit, HostMessage, NoticeKind, Say, Usage,
    entries_from_bytes, entry_to_bytes,
};
use gypaete_term::pty::Command;
use rustix::process::{Pid, Signal, kill_process_group};

use crate::{Conversing, Event, HostError, now_unix_ms, spawn_thread, write_for_the_user};

/// What is in the terminal of a session that has none of its own, for a
/// client that knows nothing of conversations.
pub(crate) const SHOWN_IN_TERMINAL: &str = "The agent of this session runs without its terminal. \
     A window of this version\r\nof Gypaete or a later one shows its conversation.\r\n\r\n";

/// How much is kept of what the program printed last, to say why it ended.
const LAST_PRINTED: usize = 2 << 10;

/// How long what the program wrote can take to arrive once it has ended,
/// when something it left behind still holds its output.
const LAST_LINES: Duration = Duration::from_secs(1);

/// How many clients can wait for something new.
const MAX_WAITING: usize = super::MAX_SUBSCRIPTIONS;

pub(crate) struct Talk {
    conversation: Conversation,
    /// The lines to write to the program. `None` once it has ended.
    input: Option<Sender<String>>,
    process: u32,
    /// The clients that have everything and wait for more: the ticket of
    /// each, and what it asked with.
    waiting: HashMap<u64, (u64, ConversationRequest)>,
    answers: Vec<HostMessage>,
    file: Option<PathBuf>,
    last_printed: Vec<u8>,
}

impl Talk {
    pub(crate) fn start(
        command: &Command,
        conversing: &Conversing,
        events: &SyncSender<Event>,
    ) -> Result<Self, HostError> {
        let entries = match &conversing.file {
            Some(file) => match std::fs::read(file) {
                Ok(bytes) => entries_from_bytes(&bytes),
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        log::warn!("cannot read {}: {error}", file.display());
                    }
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        let cwd = match &command.cwd {
            Some(cwd) => cwd.clone(),
            None => std::env::current_dir().unwrap_or_default(),
        };
        let child = spawn(command)?;
        let process = child.id();
        let input = follow(child, events).map_err(HostError::Thread)?;

        let went_on = !entries.is_empty();
        let mut talk = Self {
            conversation: Conversation::new(cwd, &command.args, entries),
            input: Some(input),
            process,
            waiting: HashMap::new(),
            answers: Vec::new(),
            file: conversing.file.clone(),
            last_printed: Vec::new(),
        };
        // Whole once: what the run before changed twice is there twice.
        talk.keep_all();
        if conversing.from_terminal {
            talk.conversation.note(NoticeKind::InTerminal, "");
        } else if went_on {
            talk.conversation.note(NoticeKind::StartedAgain, "");
        }
        // Once: what was asked already is not asked again in a conversation
        // that the agent cannot take up.
        if !conversing.first.is_empty() && !went_on {
            talk.conversation.asked(&ConversationRequest::Say(Say {
                key: format!("first-{}", now_unix_ms()),
                text: conversing.first.clone(),
                pictures: Vec::new(),
            }));
        }
        talk.write();
        Ok(talk)
    }

    pub(crate) fn process_id(&self) -> u32 {
        self.process
    }

    /// Takes a line of the program. Returns it when it is none of the
    /// conversation: what something around the agent printed.
    pub(crate) fn heard<'a>(&mut self, line: &'a [u8]) -> Option<&'a [u8]> {
        if line.first() != Some(&b'{') {
            self.printed(line);
            return (!line.is_empty()).then_some(line);
        }
        self.conversation.heard(line);
        self.write();
        None
    }

    pub(crate) fn printed(&mut self, bytes: &[u8]) {
        self.last_printed.extend_from_slice(bytes);
        if !bytes.ends_with(b"\n") {
            self.last_printed.push(b'\n');
        }
        let over = self.last_printed.len().saturating_sub(LAST_PRINTED);
        self.last_printed.drain(..over);
    }

    pub(crate) fn take_usage(&mut self) -> Option<Usage> {
        self.conversation.take_usage()
    }

    pub(crate) fn take_title(&mut self) -> Option<String> {
        self.conversation.take_title()
    }

    /// The program has ended.
    pub(crate) fn left(&mut self, exit: Exit) {
        self.input = None;
        let how = match exit.code {
            Some(0) => "The agent has ended.".to_owned(),
            Some(code) => format!("The agent has ended, with the code {code}."),
            None => "The agent was stopped by a signal.".to_owned(),
        };
        let printed = String::from_utf8_lossy(&self.last_printed);
        let printed = printed.trim();
        let why = if printed.is_empty() || exit.code == Some(0) {
            how
        } else {
            format!("{how}\n{printed}")
        };
        self.conversation.ended(&why);
        self.keep();
    }

    /// Does what a client asks. What there is to answer is in
    /// [`Self::answers`], now or once there is something.
    pub(crate) fn asked(&mut self, subscription: u64, ticket: u64, request: ConversationRequest) {
        match self.conversation.asked(&request) {
            Some(reply) => self.answer(subscription, ticket, reply),
            None if self.waiting.len() < MAX_WAITING
                || self.waiting.contains_key(&subscription) =>
            {
                // One that asks again wants one answer.
                self.waiting.insert(subscription, (ticket, request));
            }
            None => {}
        }
        self.write();
    }

    fn answer(&mut self, subscription: u64, ticket: u64, reply: ConversationReply) {
        // What nobody waits an answer for, as what the daemon says itself.
        if ticket != 0 {
            self.answers.push(HostMessage::Conversation {
                subscription,
                ticket,
                reply,
            });
        }
    }

    /// What there is to send, to whoever asked and to those that waited for
    /// something new.
    pub(crate) fn answers(&mut self) -> Vec<HostMessage> {
        let waiting = std::mem::take(&mut self.waiting);
        for (subscription, (ticket, request)) in waiting {
            self.asked(subscription, ticket, request);
        }
        std::mem::take(&mut self.answers)
    }

    pub(crate) fn forget(&mut self, subscription: u64) {
        self.waiting.remove(&subscription);
    }

    pub(crate) fn forget_everybody(&mut self) {
        self.waiting.clear();
        self.answers.clear();
    }

    /// Writes what there is for the program, and for the next run.
    fn write(&mut self) {
        for line in self.conversation.take_lines() {
            if let Some(input) = &self.input {
                // Fails once the program is gone, which is heard of.
                let _ = input.send(line);
            }
        }
        self.keep();
    }

    /// Adds what is new to the file of the conversation. Whatever prevents
    /// it is said once: the conversation goes on, and will not be there the
    /// next time.
    fn keep(&mut self) {
        if self.conversation.thread_mut().take_emptied() {
            self.keep_all();
        }
        let entries = self.conversation.thread_mut().to_keep();
        let Some(file) = self.file.as_ref().filter(|_| !entries.is_empty()) else {
            return;
        };
        let bytes: Vec<u8> = entries.iter().flat_map(entry_to_bytes).collect();
        let written = File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(file)
            .and_then(|mut file| file.write_all(&bytes));
        if let Err(error) = written {
            log::warn!(
                "cannot keep the conversation in {}: {error}",
                file.display()
            );
            self.file = None;
        }
    }

    fn keep_all(&mut self) {
        let Some(file) = &self.file else {
            return;
        };
        let thread = self.conversation.thread();
        let bytes: Vec<u8> = thread.all().flat_map(entry_to_bytes).collect();
        if let Err(error) = write_for_the_user(file, &bytes) {
            log::warn!(
                "cannot keep the conversation in {}: {error}",
                file.display()
            );
            self.file = None;
        }
    }
}

impl Drop for Talk {
    /// Lets go of the program, with whatever it started that is still of
    /// its group, as closing its terminal would.
    fn drop(&mut self) {
        if self.input.take().is_some()
            && let Some(group) = i32::try_from(self.process).ok().and_then(Pid::from_raw)
        {
            let _ = kill_process_group(group, Signal::TERM);
        }
    }
}

fn spawn(command: &Command) -> Result<Child, HostError> {
    let program = match &command.program {
        Some(program) => program.clone(),
        None => "claude".into(),
    };
    let mut started = std::process::Command::new(&program);
    started
        .args(&command.args)
        .envs(command.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // What ends it must end what it started, and not this program.
        .process_group(0);
    if let Some(cwd) = &command.cwd {
        started.current_dir(cwd);
    }
    started.spawn().map_err(|source| HostError::Program {
        program: program.to_string_lossy().into_owned(),
        source,
    })
}

/// Starts the threads that serve the program, and returns what its lines are
/// given to.
fn follow(mut child: Child, events: &SyncSender<Event>) -> io::Result<Sender<String>> {
    let (input, lines) = mpsc::channel::<String>();
    if let Some(stdin) = child.stdin.take() {
        spawn_thread("gypaete-agent-writer", move || write_loop(stdin, &lines))?;
    }
    // Nothing is sent on it: it closes once the whole output was read.
    let (reading, read) = mpsc::channel::<()>();
    if let Some(stdout) = child.stdout.take() {
        let (events, reading) = (events.clone(), reading.clone());
        spawn_thread("gypaete-agent-reader", move || {
            let mut stdout = BufReader::new(stdout);
            let mut line = Vec::new();
            while stdout
                .read_until(b'\n', &mut line)
                .is_ok_and(|read| read != 0)
            {
                let end = line.trim_ascii_end().len();
                line.truncate(end);
                // A host that is busy has the program wait.
                if events.send(Event::Said(std::mem::take(&mut line))).is_err() {
                    break;
                }
            }
            drop(reading);
        })?;
    }
    if let Some(mut stderr) = child.stderr.take() {
        let events = events.clone();
        spawn_thread("gypaete-agent-errors", move || {
            let mut buffer = [0; 4096];
            while let Ok(read @ 1..) = stderr.read(&mut buffer) {
                // There is no terminal to add what one expects.
                let text = String::from_utf8_lossy(&buffer[..read]).replace('\n', "\r\n");
                if events.send(Event::Printed(text.into_bytes())).is_err() {
                    break;
                }
            }
            drop(reading);
        })?;
    }
    let events = events.clone();
    spawn_thread("gypaete-agent-waiter", move || {
        let code = match child.wait() {
            Ok(status) if status.signal().is_none() => {
                status.code().and_then(|code| u32::try_from(code).ok())
            }
            _ => None,
        };
        // What it said last is heard before it is said to be gone.
        let _ = read.recv_timeout(LAST_LINES);
        let _ = events.send(Event::Left(Exit { code }));
    })?;
    Ok(input)
}

fn write_loop(mut stdin: ChildStdin, lines: &mpsc::Receiver<String>) {
    while let Ok(line) = lines.recv() {
        let written = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush());
        if written.is_err() {
            return;
        }
    }
}
