//! The daemons of the other computers of the user, reached through the
//! link (ADR 0050): `gypaete-link`, which gives each paired computer a
//! socket in the runtime directory that looks like the one of a daemon.
//!
//! A client that finds the link missing starts it, as it starts a daemon.
//! It never starts the daemon of another computer: the link there does.

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read as _, Write as _};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use gypaete_proto::local::{
    READY_LINE, RUNTIME_DIR_VARIABLE, RuntimeDir, build_of, is_computer_name,
};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use crate::names::{Computer, marks};
use crate::start::{open_log, sibling};
use crate::{Client, ClientError, ClientEvent, SessionInfo};

/// A log larger than this, in bytes, is put aside when a link is started.
const LOG_LIMIT: u64 = 1 << 20;

/// The program of the link: the `gypaete-link` installed next to the
/// running program, else whichever is on the `PATH`.
pub fn link_program() -> PathBuf {
    sibling("gypaete-link")
}

/// Whether a link runs for `directory`.
pub fn link_is_running(directory: &RuntimeDir) -> bool {
    UnixStream::connect(directory.link_socket()).is_ok()
}

/// Starts the link for `directory` and returns once one is ready, whether
/// it is the one started here or another that got there first. It
/// outlives the program that started it, and logs to `link.log` in the
/// directory.
pub fn start_link(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    let failed = |reason: String| ClientError::StartLink {
        program: program.to_owned(),
        reason,
    };
    directory.create().map_err(|error| {
        failed(format!(
            "cannot create {}: {error}",
            directory.path().display()
        ))
    })?;
    let log = directory.path().join("link.log");
    let log_file = open_log(&log, LOG_LIMIT)
        .map_err(|error| failed(format!("cannot open {}: {error}", log.display())))?;
    let mut child = Command::new(program)
        .arg("run")
        .env(RUNTIME_DIR_VARIABLE, directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log_file)
        // A group of its own: closing the terminal or the window this
        // client runs in must not take the link with it.
        .process_group(0)
        .spawn()
        .map_err(|error| failed(error.to_string()))?;
    let mut line = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut line);
    }
    let _ = thread::Builder::new()
        .name("gypaete-link-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        });
    match line.trim_end() {
        READY_LINE => Ok(()),
        "" => Err(failed(format!(
            "it stopped before it was ready; see {}",
            log.display()
        ))),
        reason => Err(failed(reason.to_owned())),
    }
}

/// What a request to the link says it speaks (see `control.rs` there).
const LINK_VERSION: u64 = 1;

/// Asks the link of `directory` one thing, as a line of JSON, and returns
/// its first answer; `None` when no link runs. An answer that says `error`
/// is returned as an error, in the words of the link.
pub fn ask_link(
    directory: &RuntimeDir,
    mut request: serde_json::Value,
) -> io::Result<Option<serde_json::Value>> {
    let Ok(stream) = UnixStream::connect(directory.link_socket()) else {
        return Ok(None);
    };
    request["link"] = serde_json::json!(LINK_VERSION);
    let mut writer = &stream;
    writeln!(writer, "{request}")?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    if line.is_empty() {
        return Err(io::Error::other("the link hung up"));
    }
    let answer: serde_json::Value = serde_json::from_str(&line).map_err(io::Error::other)?;
    match answer.get("error").and_then(serde_json::Value::as_str) {
        Some(why) => Err(io::Error::other(why.to_owned())),
        None => Ok(Some(answer)),
    }
}

/// Asks the link of `directory` for the repository `repository` of the
/// paired computer `computer`, as a `git fetch` does (ADR 0053). What is
/// written to the connection that is returned goes to the `git upload-pack`
/// of that computer, and what it answers is read there. An error is in the
/// words of the link.
pub fn fetch_through_link(
    directory: &RuntimeDir,
    computer: &str,
    repository: &str,
) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(directory.link_socket())
        .map_err(|_| io::Error::other("no link runs, which reaches the other computers"))?;
    let request = serde_json::json!({
        "link": LINK_VERSION, "ask": "git", "name": computer, "repository": repository,
    });
    let mut both = &stream;
    writeln!(both, "{request}")?;
    // To the end of the line and no further: the rest is for git.
    let mut line = Vec::new();
    let mut byte = [0];
    while line.last() != Some(&b'\n') {
        if both.read(&mut byte)? == 0 {
            return Err(io::Error::other("the link hung up"));
        }
        line.push(byte[0]);
    }
    let answer: serde_json::Value = serde_json::from_slice(&line).map_err(io::Error::other)?;
    match answer.get("error").and_then(serde_json::Value::as_str) {
        Some(why) => Err(io::Error::other(why.to_owned())),
        None => Ok(stream),
    }
}

/// Puts `program` in the place of the link that runs for `directory`, when
/// it is another build (ADR 0062), as the daemon is replaced on request
/// (ADR 0019). Whether it did: nothing is done when no link runs, or when
/// it is this build. The connections to the other computers end, and their
/// clients connect again as after any loss.
pub fn replace_link(program: &Path, directory: &RuntimeDir) -> Result<bool, ClientError> {
    let failed = |reason: String| ClientError::StartLink {
        program: program.to_owned(),
        reason,
    };
    let Some(status) = ask_link(directory, serde_json::json!({"ask": "status"}))
        .map_err(|error| failed(error.to_string()))?
    else {
        return Ok(false);
    };
    let running = status.get("build").and_then(serde_json::Value::as_str);
    if running.is_some() && running == build_of(program).as_deref() {
        return Ok(false);
    }
    ask_link(directory, serde_json::json!({"ask": "stop"}))
        .map_err(|error| failed(format!("the link that runs did not stop: {error}")))?;
    // Gone once its lock is free, which it holds until it ends.
    if let Ok(lock) = std::fs::File::open(directory.link_lock()) {
        let _ = lock.lock();
    }
    start_link(program, directory)?;
    Ok(true)
}

impl Client {
    /// Connects to the daemon of the paired computer called `computer`,
    /// through the link, which is started if it does not run. `software`
    /// and `on_event` are as for [`Client::connect`].
    pub fn connect_to_computer(
        directory: &RuntimeDir,
        computer: &str,
        program: &Path,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let socket = directory
            .computer_socket(computer)
            .filter(|_| is_computer_name(computer))
            .ok_or_else(|| ClientError::NoSuchComputer(computer.to_owned()))?;
        if !link_is_running(directory) {
            start_link(program, directory)?;
        }
        match Client::connect_through(&socket, computer, software, on_event) {
            Err(error) if error.is_not_running() => {
                Err(ClientError::NoSuchComputer(computer.to_owned()))
            }
            other => other,
        }
    }
}

/// Connects to the daemon of a paired computer through the link that runs,
/// subscribes, and returns the sessions there, named by it. This waits for
/// that computer to answer. `on_event` hears what its daemon says from then
/// on, in the names that daemon gives, and can hear it before this returns.
///
/// With `waits` no daemon is started there: this returns once one runs
/// ([`Client::connect_waiting`]).
pub fn reach_computer(
    directory: &RuntimeDir,
    computer: &Computer,
    software: &str,
    waits: bool,
    on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
) -> Result<(Client, Vec<SessionInfo>), ClientError> {
    let name = computer.name().unwrap_or_default();
    let socket = directory
        .computer_socket(name)
        .ok_or_else(|| ClientError::NoSuchComputer(name.to_owned()))?;
    let client = if waits {
        Client::connect_waiting(&socket, name, software, on_event)
    } else {
        Client::connect_through(&socket, name, software, on_event)
    }?;
    // In this order: a session that appears in between is in both the list
    // and the events, which is harmless; the other way round it would be in
    // neither.
    client.subscribe()?;
    let mut sessions = client.list_sessions()?;
    for session in &mut sessions {
        computer.name_session(session);
    }
    Ok((client, sessions))
}

/// What a question asked of a daemon away from the main thread, which can
/// have to be asked again before it was answered.
#[derive(Clone, Copy, Debug, Default)]
pub struct Listing {
    /// It is being asked.
    busy: bool,
    /// It changed since it was asked.
    again: bool,
}

impl Listing {
    /// Whether to ask now. When it is being asked already, it is asked
    /// again once there is an answer.
    pub fn begins(&mut self) -> bool {
        if self.busy {
            self.again = true;
            return false;
        }
        self.busy = true;
        true
    }

    /// Whether it is being asked.
    pub fn is_busy(self) -> bool {
        self.busy
    }

    /// The answer is there: whether to ask again.
    pub fn ends(&mut self) -> bool {
        self.busy = false;
        std::mem::take(&mut self.again)
    }
}

/// A paired computer, as [`LinkStatus::paired_since`] finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedComputer {
    pub computer: Computer,
    pub status: ComputerStatus,
    /// Something happened since that makes it worth trying to connect to,
    /// for a client that is not connected to it.
    pub worth_trying: bool,
}

/// What the link of this computer says of itself, as it answers `watch` on
/// `link.sock`: whether this computer is open to the others, and where each
/// paired computer stands (ADR 0051).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkStatus {
    /// Paired computers can connect to this one.
    pub accepting: bool,
    /// The paired computers, in the order of their list.
    pub computers: Vec<ComputerStatus>,
    /// Which build of `gypaete-link` runs (ADR 0019 and 0062): `None` for a
    /// link too old to say it.
    pub build: Option<String>,
    /// Whether the user wants this computer to let the others in: it does
    /// not while no computer is paired, or when its port cannot be bound.
    pub wants_to_accept: bool,
    /// What this computer offers the others to call it: its host name.
    pub name: Option<String>,
    /// Why this computer lets nobody in though it should: its port cannot
    /// be bound, or its list of computers cannot be read.
    pub trouble: Option<String>,
    /// The computers heard on the local network that can be asked to pair.
    pub pairable: Vec<Pairable>,
    /// This computer is offline (ADR 0062): no connection either way.
    pub offline: bool,
    /// The others see this computer on the local network and can ask it to
    /// pair: its page "Computers" is shown (ADR 0067).
    pub seen: bool,
    /// They could, until too many requests ended without a yes: they can
    /// again once the page is opened again.
    pub spent: bool,
    /// Whether the paired computers are reached from other networks too
    /// (ADR 0068).
    pub anywhere: Anywhere,
    /// The relay this computer is at, by its name; `None` while it is at
    /// none.
    pub relay: Option<String>,
    /// The paired phones (ADR 0070), which reach this computer and are not
    /// reached. `None` for a link that is too old to know of them.
    pub phones: Option<Vec<ComputerStatus>>,
}

/// Whether this computer reaches the paired ones, and is reached, from other
/// networks than the one they share, through a relay when it has to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anywhere {
    /// The link is too old to know of it.
    #[default]
    Unknown,
    /// The user was not asked yet: it is as if they had said no.
    NotSaid,
    /// What the user said.
    Said(bool),
}

/// A computer heard on the local network that can be asked to pair: the
/// name it offers, and how it is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairable {
    pub name: String,
    pub asked: AskedBy,
}

/// How a computer of the local network is asked to pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskedBy {
    /// With the line it shows for two minutes (ADR 0062).
    Line(String),
    /// By its key, while its page "Computers" is shown (ADR 0067).
    Key(String),
}

/// One paired computer, as the link tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerStatus {
    /// What this computer calls it.
    pub name: String,
    /// How many connections it has to this computer, and this one to it.
    pub connections_in: u64,
    pub connections_out: u64,
    /// The link heard it on the local network.
    pub nearby: bool,
    /// Why it refused this computer the last time, if it did.
    pub refused: Option<String>,
    /// The user disconnected it here (ADR 0062): it is refused, both ways,
    /// until it is connected again.
    pub disconnected: bool,
    /// Whether what is said with it goes through a relay now. `None` when it
    /// is not connected, or the link does not say.
    pub through_relay: Option<bool>,
}

impl ComputerStatus {
    /// Whether it is connected now, in either direction.
    pub fn is_connected(&self) -> bool {
        self.connections_in + self.connections_out > 0
    }

    fn list(said: &[serde_json::Value]) -> Vec<Self> {
        said.iter().filter_map(Self::from_json).collect()
    }

    fn from_json(said: &serde_json::Value) -> Option<Self> {
        let number = |key: &str| said.get(key).and_then(serde_json::Value::as_u64);
        let yes = |key: &str| said.get(key).and_then(serde_json::Value::as_bool);
        Some(Self {
            name: text(said, "name")?,
            connections_in: number("in").unwrap_or_default(),
            connections_out: number("out").unwrap_or_default(),
            nearby: yes("nearby") == Some(true),
            refused: text(said, "refused"),
            disconnected: yes("disconnected") == Some(true),
            through_relay: yes("through_relay"),
        })
    }
}

impl LinkStatus {
    /// How many paired computers are connected now, in either direction.
    pub fn connected(&self) -> usize {
        self.computers
            .iter()
            .filter(|computer| computer.is_connected())
            .count()
    }

    /// The paired computers, and which of them a client that is not
    /// connected to them tries now (ADR 0050). Nothing is tried on a timer:
    /// a computer is when it was just paired, when the link hears it on the
    /// local network, when it connects to this one, when it is connected
    /// again or this computer leaves offline, and when the link starts.
    ///
    /// `before` is what the link said before this; `None` when none ran.
    pub fn paired_since(&self, before: Option<&LinkStatus>) -> Vec<PairedComputer> {
        fn named(status: &LinkStatus) -> impl Iterator<Item = (Computer, &ComputerStatus)> {
            let marks = marks(status.computers.iter().map(|one| one.name.as_str()));
            marks
                .into_iter()
                .zip(&status.computers)
                .map(|((name, mark), status)| (Computer::paired(name, mark), status))
        }
        let known: Vec<_> = before.into_iter().flat_map(named).collect();
        let back_online = before.is_some_and(|before| before.offline) && !self.offline;
        named(self)
            .map(|(computer, status)| {
                let known = known.iter().find(|(known, _)| *known == computer);
                let worth_trying = known.is_none_or(|(_, before)| {
                    let heard = status.nearby && !before.nearby;
                    let came = status.connections_in > 0 && before.connections_in == 0;
                    let connected_again = before.disconnected && !status.disconnected;
                    heard || came || connected_again || back_online
                });
                PairedComputer {
                    computer,
                    status: status.clone(),
                    worth_trying,
                }
            })
            .collect()
    }

    /// Why the computer called `name` is not to be tried: the link would
    /// refuse at once (ADR 0062).
    pub fn why_not_tried(&self, name: &str) -> Option<&'static str> {
        if self.offline {
            return Some("Offline");
        }
        let mut computers = self.computers.iter();
        computers
            .any(|computer| computer.name == name && computer.disconnected)
            .then_some("Disconnected here")
    }

    /// What is understood of a line of the link. `None` for one that is not
    /// a status, such as the refusal of a link of another version.
    pub fn from_json(line: &serde_json::Value) -> Option<Self> {
        let computers = ComputerStatus::list(line.get("computers")?.as_array()?);
        let phones = line.get("phones").and_then(serde_json::Value::as_array);
        Some(Self {
            phones: phones.map(|phones| ComputerStatus::list(phones)),
            accepting: line.get("accepting").and_then(serde_json::Value::as_bool) == Some(true),
            computers,
            build: line
                .get("build")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            wants_to_accept: line
                .get("wants_to_accept")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            name: text(line, "name"),
            trouble: text(line, "book_error").or_else(|| text(line, "bind_error")),
            pairable: line
                .get("pairable")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|pairable| {
                    let asked = match (text(pairable, "line"), text(pairable, "key")) {
                        (Some(line), _) => AskedBy::Line(line),
                        (None, Some(key)) => AskedBy::Key(key),
                        (None, None) => return None,
                    };
                    Some(Pairable {
                        name: text(pairable, "name")?,
                        asked,
                    })
                })
                .collect(),
            offline: line.get("offline").and_then(serde_json::Value::as_bool) == Some(true),
            seen: line.get("seen").and_then(serde_json::Value::as_bool) == Some(true),
            spent: line.get("spent").and_then(serde_json::Value::as_bool) == Some(true),
            anywhere: match line.get("anywhere") {
                None => Anywhere::Unknown,
                Some(said) => said.as_bool().map_or(Anywhere::NotSaid, Anywhere::Said),
            },
            relay: text(line, "relay"),
        })
    }
}

/// What a pairing tells, as the link says it (ADR 0051 and 0062).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingNews {
    /// This computer waits for the other one, for `seconds`. `line` is what
    /// to type there when the two share no local network.
    Waiting { line: String, seconds: u64 },
    /// Both computers show this code, the other being `from`: the user says
    /// whether it is the same on both.
    Code { code: String, from: String },
    /// Both said yes: the other computer is called `name` here. Whether it
    /// said that it kept this one too.
    Paired { name: String, confirmed: bool },
    /// It ended without a pairing, for the reason `why`; nothing was kept.
    /// `help` is what the user can do about it, when there is something.
    Ended { why: String, help: Option<String> },
}

/// A pairing under way, asked of the link of this computer. Dropping it
/// ends the pairing: the user left, which is a no.
#[derive(Debug)]
pub struct Pairing {
    stream: UnixStream,
}

impl Pairing {
    /// Asks for this computer to be paired, for two minutes. `told` hears
    /// what the pairing says, from a thread of its own, until it ends.
    pub fn ask(
        directory: &RuntimeDir,
        program: &Path,
        told: impl FnMut(PairingNews) + Send + 'static,
    ) -> Result<Self, ClientError> {
        Self::start(directory, program, serde_json::json!({"ask": "pair"}), told)
    }

    /// The same, for a phone, which reads the line it waits with as a code
    /// (ADR 0070): see [`crate::QrCode`].
    pub fn ask_a_phone(
        directory: &RuntimeDir,
        program: &Path,
        told: impl FnMut(PairingNews) + Send + 'static,
    ) -> Result<Self, ClientError> {
        let request = serde_json::json!({"ask": "pair", "phone": true});
        Self::start(directory, program, request, told)
    }

    /// Pairs this computer with the one that shows `line`.
    pub fn join(
        directory: &RuntimeDir,
        program: &Path,
        line: &str,
        told: impl FnMut(PairingNews) + Send + 'static,
    ) -> Result<Self, ClientError> {
        let request = serde_json::json!({"ask": "join", "line": line.trim()});
        Self::start(directory, program, request, told)
    }

    /// Asks the computer of `key`, which the link hears on the local
    /// network, to pair with this one (ADR 0067).
    pub fn request(
        directory: &RuntimeDir,
        program: &Path,
        key: &str,
        told: impl FnMut(PairingNews) + Send + 'static,
    ) -> Result<Self, ClientError> {
        let request = serde_json::json!({"ask": "request", "key": key});
        Self::start(directory, program, request, told)
    }

    fn start(
        directory: &RuntimeDir,
        program: &Path,
        request: serde_json::Value,
        mut told: impl FnMut(PairingNews) + Send + 'static,
    ) -> Result<Self, ClientError> {
        let stream = tell(directory, program, request, move |said| {
            let news = match said {
                None => PairingNews::hung_up(),
                Some(said) => match PairingNews::from_json(said) {
                    Some(news) => news,
                    None => return true,
                },
            };
            let over = matches!(news, PairingNews::Paired { .. } | PairingNews::Ended { .. });
            told(news);
            !over
        })?;
        Ok(Self { stream })
    }

    /// Says whether the code is the same on both computers.
    pub fn answer(&self, same: bool) -> io::Result<()> {
        let mut writer = &self.stream;
        writeln!(writer, "{}", serde_json::json!({ "answer": same }))
    }
}

/// The page "Computers" while it is shown (ADR 0067): the computers of the
/// local network see this one, and can ask it to pair. Dropping it ends
/// that.
#[derive(Debug)]
pub struct PageShown {
    stream: UnixStream,
}

impl PageShown {
    /// Has this computer be seen. `told` hears, from a thread of its own,
    /// what comes of each request, with the number of the request, and
    /// `None` once the link hung up or does not know what is asked.
    pub fn show(
        directory: &RuntimeDir,
        program: &Path,
        mut told: impl FnMut(Option<(u64, PairingNews)>) + Send + 'static,
    ) -> Result<Self, ClientError> {
        let request = serde_json::json!({"ask": "show"});
        let stream = tell(directory, program, request, move |said| {
            let Some(said) = said else {
                told(None);
                return false;
            };
            let number = said.get("request").and_then(serde_json::Value::as_u64);
            if let (Some(number), Some(news)) = (number, PairingNews::from_json(said)) {
                told(Some((number, news)));
            }
            true
        })?;
        Ok(Self { stream })
    }

    /// Says whether the code of the request `number` is the same on both
    /// computers.
    pub fn answer(&self, number: u64, same: bool) -> io::Result<()> {
        let mut writer = &self.stream;
        let answer = serde_json::json!({ "request": number, "answer": same });
        writeln!(writer, "{answer}")
    }
}

impl Drop for PageShown {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

/// Asks the link `request`, starting one if none runs, and has `heard` take
/// each line it says, from a thread of its own, until it returns `false`;
/// `None` is that it hung up.
fn tell(
    directory: &RuntimeDir,
    program: &Path,
    mut request: serde_json::Value,
    mut heard: impl FnMut(Option<&serde_json::Value>) -> bool + Send + 'static,
) -> Result<UnixStream, ClientError> {
    let failed = |reason: String| ClientError::StartLink {
        program: program.to_owned(),
        reason,
    };
    if !link_is_running(directory) {
        start_link(program, directory)?;
    }
    let stream = UnixStream::connect(directory.link_socket())
        .map_err(|error| failed(format!("the link does not answer: {error}")))?;
    request["link"] = serde_json::json!(LINK_VERSION);
    let mut writer = &stream;
    writeln!(writer, "{request}").map_err(|error| failed(error.to_string()))?;
    let reading = stream
        .try_clone()
        .map_err(|error| failed(error.to_string()))?;
    thread::Builder::new()
        .name("gypaete-pairing".to_owned())
        .spawn(move || {
            for line in BufReader::new(reading).lines() {
                let Ok(line) = line else { break };
                let Ok(said) = serde_json::from_str(&line) else {
                    break;
                };
                if !heard(Some(&said)) {
                    return;
                }
            }
            heard(None);
        })
        .map_err(|error| failed(error.to_string()))?;
    Ok(stream)
}

impl Drop for Pairing {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

impl PairingNews {
    fn hung_up() -> Self {
        Self::Ended {
            why: "the link hung up".to_owned(),
            help: None,
        }
    }

    fn from_json(said: &serde_json::Value) -> Option<Self> {
        if let Some(why) = text(said, "error").or_else(|| text(said, "ended")) {
            return Some(Self::Ended {
                why,
                help: text(said, "help"),
            });
        }
        if let Some(line) = text(said, "line") {
            let seconds = said.get("seconds").and_then(serde_json::Value::as_u64);
            return Some(Self::Waiting {
                line,
                seconds: seconds.unwrap_or(120),
            });
        }
        if let Some(code) = text(said, "code") {
            return Some(Self::Code {
                code,
                from: text(said, "from").unwrap_or_else(|| "computer".to_owned()),
            });
        }
        let name = text(said, "paired")?;
        Some(Self::Paired {
            name,
            confirmed: said.get("confirmed").and_then(serde_json::Value::as_bool) != Some(false),
        })
    }
}

/// A text of a line of the link.
fn text(line: &serde_json::Value, key: &str) -> Option<String> {
    line.get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// How long a link whose socket just appeared is given to listen on it:
/// the socket is there an instant before.
const LISTENING: Duration = Duration::from_millis(5);
const LISTENING_TRIES: u32 = 40;

/// Follows what the link of `directory` says of itself, from a thread of
/// its own, for as long as the process runs. `told` is called with each
/// status, and with `None` when no link runs: it starts none. A link that
/// starts later is waited for, as the kernel tells that its socket is
/// there; nothing is asked meanwhile.
pub fn watch_link(
    directory: &RuntimeDir,
    told: impl Fn(Option<LinkStatus>) + Send + 'static,
) -> io::Result<()> {
    directory.create()?;
    // Watched before the first try: a link that starts in between is told.
    let watch = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(
        &watch,
        directory.path(),
        WatchFlags::CREATE | WatchFlags::MOVED_TO,
    )?;
    let socket = directory.link_socket();
    let name = socket.file_name().map(OsStr::to_owned).unwrap_or_default();
    thread::Builder::new()
        .name("gypaete-link-watch".to_owned())
        .spawn(move || {
            let mut buffer = [MaybeUninit::uninit(); 1024];
            let mut events = inotify::Reader::new(watch, &mut buffer);
            let mut appeared = false;
            loop {
                follow(&socket, appeared, &told);
                told(None);
                appeared = loop {
                    match events.next() {
                        Ok(event) => {
                            let file = event.file_name().map(|file| file.to_bytes());
                            if file == Some(name.as_bytes()) {
                                break true;
                            }
                        }
                        Err(rustix::io::Errno::INTR) => {}
                        Err(error) => {
                            log::warn!("no longer told when the link starts: {error}");
                            return;
                        }
                    }
                };
            }
        })?;
    Ok(())
}

/// Tells what the link at `socket` says of itself, until it hangs up or
/// says something else. `appeared`: its socket was just made.
fn follow(socket: &Path, appeared: bool, told: &impl Fn(Option<LinkStatus>)) {
    let mut tries = if appeared { LISTENING_TRIES } else { 1 };
    let stream = loop {
        match UnixStream::connect(socket) {
            Ok(stream) => break stream,
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused && tries > 1 => {
                tries -= 1;
                thread::sleep(LISTENING);
            }
            Err(_) => return,
        }
    };
    let mut writer = &stream;
    let asked = serde_json::json!({ "link": 1, "ask": "watch" });
    if writeln!(writer, "{asked}").is_err() {
        return;
    }
    for line in BufReader::new(&stream).lines() {
        let Ok(line) = line else {
            return;
        };
        let status = serde_json::from_str(&line)
            .ok()
            .and_then(|line| LinkStatus::from_json(&line));
        match status {
            Some(status) => told(Some(status)),
            None => {
                log::warn!("the link says what is not a status: {line}");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn what_the_link_says_is_read_as_it_writes_it() {
        let line = serde_json::json!({
            "accepting": true,
            "wants_to_accept": true,
            "port": 7393,
            "addresses": ["192.168.1.2:7393"],
            "computers": [
                {"name": "desktop", "in": 0, "out": 2, "paired": 1, "connected": 2,
                 "refused": null, "nearby": true, "through_relay": true},
                {"name": "old", "in": 0, "out": 0, "paired": 1, "connected": null,
                 "refused": "old forgot this computer", "nearby": false},
            ],
        });
        let status = LinkStatus::from_json(&line).expect("a status");
        assert!(status.accepting);
        assert_eq!(status.connected(), 1);
        assert_eq!(
            status.computers[1],
            ComputerStatus {
                name: "old".to_owned(),
                refused: Some("old forgot this computer".to_owned()),
                ..ComputerStatus::default()
            }
        );
        assert!(status.computers[0].nearby);
        assert_eq!(status.computers[0].through_relay, Some(true));
        // A link of an earlier version cannot be asked for it.
        assert_eq!(status.anywhere, Anywhere::Unknown);
        for (said, anywhere) in [
            (serde_json::Value::Null, Anywhere::NotSaid),
            (false.into(), Anywhere::Said(false)),
        ] {
            let mut line = line.clone();
            line["anywhere"] = said;
            let status = LinkStatus::from_json(&line).expect("a status");
            assert_eq!(status.anywhere, anywhere);
        }
        let refusal = serde_json::json!({"error": "this link speaks another version"});
        assert_eq!(LinkStatus::from_json(&refusal), None);
    }

    #[test]
    fn a_computer_is_tried_on_an_event_and_at_no_other_time() {
        let status = |nearby, connections_in, disconnected| LinkStatus {
            computers: vec![ComputerStatus {
                name: "desktop".to_owned(),
                nearby,
                connections_in,
                disconnected,
                ..ComputerStatus::default()
            }],
            ..LinkStatus::default()
        };
        let away = status(false, 0, false);
        let tried = |before: Option<&LinkStatus>, now: &LinkStatus| {
            let paired = now.paired_since(before);
            assert_eq!(paired[0].computer.name(), Some("desktop"));
            paired[0].worth_trying
        };
        // The link starts, or the computer was just paired.
        assert!(tried(None, &away));
        assert!(tried(Some(&LinkStatus::default()), &away));
        // Heard, it came, or is connected again.
        assert!(tried(Some(&away), &status(true, 0, false)));
        assert!(tried(Some(&away), &status(false, 1, false)));
        assert!(tried(Some(&status(false, 0, true)), &away));
        // Nothing of it changed, or only for the worse.
        assert!(!tried(Some(&away), &away));
        assert!(!tried(Some(&status(true, 1, false)), &away));
        assert!(!tried(
            Some(&status(true, 1, false)),
            &status(true, 2, false)
        ));

        let offline = LinkStatus {
            offline: true,
            ..away.clone()
        };
        assert_eq!(offline.why_not_tried("desktop"), Some("Offline"));
        assert!(tried(Some(&offline), &away));
        assert_eq!(away.why_not_tried("desktop"), None);
        let disconnected = status(true, 0, true);
        assert_eq!(
            disconnected.why_not_tried("desktop"),
            Some("Disconnected here")
        );
    }

    /// A link that starts after the watch is told by the kernel, and one
    /// that stops is told as none.
    #[test]
    fn a_link_is_followed_from_when_it_starts_until_it_stops() {
        let path = std::env::temp_dir().join(format!("gyp-lw-{}", std::process::id()));
        let directory = RuntimeDir::new(&path);
        let (sender, told) = mpsc::channel();
        watch_link(&directory, move |status| {
            let _ = sender.send(status);
        })
        .expect("watched");
        let patience = Duration::from_secs(20);
        assert_eq!(told.recv_timeout(patience), Ok(None));

        let listener = UnixListener::bind(directory.link_socket()).expect("listen");
        let (stream, _) = listener.accept().expect("the watch connects");
        let mut asked = String::new();
        BufReader::new(&stream)
            .read_line(&mut asked)
            .expect("asked");
        let asked: serde_json::Value = serde_json::from_str(&asked).expect("JSON");
        assert_eq!(asked, serde_json::json!({"link": 1, "ask": "watch"}));
        let mut writer = &stream;
        for accepting in [false, true] {
            let status = serde_json::json!({"accepting": accepting, "computers": []});
            writeln!(writer, "{status}").expect("told");
            let expected = LinkStatus {
                accepting,
                computers: Vec::new(),
                build: None,
                wants_to_accept: true,
                ..LinkStatus::default()
            };
            assert_eq!(told.recv_timeout(patience), Ok(Some(expected)));
        }
        drop(stream);
        assert_eq!(told.recv_timeout(patience), Ok(None));
        let _ = std::fs::remove_dir_all(&path);
    }
}
