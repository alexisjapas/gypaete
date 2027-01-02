//! A daemon serving real programs, with a test that speaks the client
//! protocol directly. Hosts run on threads of the test process, so they
//! outlive a daemon that is stopped, as host processes do.

use std::ffi::OsStr;
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_daemon::{
    Daemon, DaemonConfig, DaemonError, Following, FromComputer, GhCli, GitCli, HostLauncher,
    Launch, LeakTools, OtherComputers, PairedComputer, Reaching, Source, ThreadLauncher,
};
use gypaete_proto::handshake::{self, Peer, Protocol};
use gypaete_proto::local::{REPOSITORY_VARIABLE, RuntimeDir, WORKTREE_VARIABLE, build_of};
use gypaete_proto::{
    AgentChoice, AgentEvent, AgentEventKind, AnswerDecision, AnswerStep, Approval, Ask, Asked,
    Audience, Auto, AutoRequest, AutoRun, AutoState, AutoStep, BeginAuto, Candidate, Card,
    ChangedFile, Check, CheckOutcome, ClientMessage, ClientRequest, Combination, CombinedMember,
    CommitChanges, Comparison, Conflict, ConversationReply, ConversationRequest, CreateSession,
    Decision, DecisionChoice, DecisionList, Document, Entry, EntryKind, ErrorCode, ErrorReply,
    Exit, FileExtent, ForeseeTopics, ForeseenTopic, Foresight, HandoverStep, InWorktree, Input,
    Leaks, LineChange, LookForLeaks, Looked, MainBranch, MergeTogether, MergedTogether,
    OpenPullRequest, OtherMain, Outcome, Overview, Point, Proposal, PullRequest, PullRequestDraft,
    PullRequestRequest, PullRequestState, Query, QueryAnswer, Question, QuestionChange,
    QuestionRequest, QuestionStep, ReadChange, ReadDecisionDocument, ReadLines, Readiness,
    Receiver, Remains, RemoteBranch, RepositoryInfo, Resize, ReviewStep, Say, Sender, ServerEvent,
    ServerMessage, ServerReply, SessionId, SessionInfo, SessionReview, StartSession, Status,
    SwitchSession, Together, TogetherRequest, TogetherStep, TopicFiles, UpdateStep, Usage,
    UsageLimit, Verdict, WorktreeInfo,
};
use gypaete_term::{GridSize, Modes, Snapshot};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the daemon is told the `gypaete` program is, unless a test wrote a
/// stand-in for it. Nothing runs it.
const HOOK_PROGRAM: &str = "/opt/gypaete/bin/gypaete";

/// What stands in for `gypaete` where a test needs a worktree to be set
/// up, or a program to be run again: it shows how it was started, then
/// does what `gypaete after-setup` does, or what `gypaete run-again` does
/// once the user has said so.
const FAKE_GYPAETE: &str = r#"#!/bin/sh
printf '%s\r\n' "gypaete: $*"
case $1 in
after-setup)
    script=$2
    shift 3
    "$script" || {
        status=$?
        mkdir -p "$GYPAETE_RUNTIME_DIR/agents/$GYPAETE_SESSION"
        : > "$GYPAETE_RUNTIME_DIR/agents/$GYPAETE_SESSION/setup-failed"
        exit $status
    }
    ;;
run-again) shift 2 ;;
*) exit 64 ;;
esac
exec "$@"
"#;

/// What stands in for the shell of the user: it shows how it was started,
/// then repeats what it is sent.
const FAKE_SHELL: &str = r#"#!/bin/sh
printf '%s\r\n' "a shell in $PWD"
exec cat
"#;

/// A program named like an agent, which shows what it was started with and
/// then repeats what it is sent.
const FAKE_AGENT: &str = r#"#!/bin/sh
printf '%s\r\n' "args: $*" "session: $GYPAETE_SESSION" "directory: $GYPAETE_RUNTIME_DIR"
exec cat
"#;

/// A program that shows the line Claude Code takes its requests on, with what
/// is typed on it, which the key that erases empties. Each request is added to
/// a file next to the worktree it runs in.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
stty raw -echo
rule='────────────────────'
line=
printf '\033[?2004h'
while :; do
    printf '\033[2J\033[H%s\r\n❯ %s\r\n%s\033[2;3H' "$rule" "$line" "$rule"
    typed=$(dd bs=4096 count=1 2>/dev/null) || exit
    case $typed in
        '') exit ;;
        *$(printf '\177')) line= ;;
        *$(printf '\r')) printf '%s\n' "$line$typed" >>"$PWD.asked"; line= ;;
        *) line=$line$typed ;;
    esac
done
"#;

/// Runs git in `directory` the way the tests need it: without the
/// configuration of whoever runs them, which could sign commits, run hooks
/// or rename the first branch. Returns what it printed.
fn git(directory: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn text(path: &Path) -> String {
    path.to_str().expect("a path that is text").to_owned()
}

/// A runtime directory that goes away with the test.
struct TestDir(RuntimeDir);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // Short on purpose: the path of a socket is limited to about a
        // hundred bytes.
        let path = std::env::temp_dir().join(format!(
            "gyp-d-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self(RuntimeDir::new(path))
    }

    fn start(&self) -> Daemon {
        self.try_start().expect("the daemon starts")
    }

    fn try_start(&self) -> Result<Daemon, DaemonError> {
        Daemon::start(self.config())
    }

    /// Starts a daemon in the place of the one that runs, which has to be
    /// served as the process of a daemon serves it: until it is asked to
    /// stop.
    fn replace(&self) -> Daemon {
        Daemon::replace(self.config()).expect("the daemon takes the place of the other")
    }

    fn config(&self) -> DaemonConfig {
        DaemonConfig {
            runtime_dir: self.0.clone(),
            launcher: Arc::new(StandIns(self.0.path().join("bin"))),
            program: self.program(),
            git: Arc::new(self.git()),
            // A stand-in, which only some tests write: nothing here goes to
            // GitHub.
            forge: Arc::new(GhCli::new(self.fake_gh())),
            data_dir: self.data_dir(),
            others: None,
            // Those a test put there, and never those of whoever runs it.
            programs: Some(self.0.path().join("programs").into()),
            leaks: LeakTools::default(),
        }
    }

    fn client(&self) -> TestClient {
        TestClient::connect(&self.0.daemon_socket())
    }

    /// Stops every session and the daemon, as a client that is asked to
    /// stop everything does. Returns once nothing runs.
    fn stop_everything(&self, daemon: Daemon) {
        let serving = thread::spawn(move || daemon.wait());
        self.client().expect_ok(ClientRequest::Quit);
        serving.join().expect("the daemon stopped");
    }

    /// Where the daemon keeps what outlasts the sessions of this directory:
    /// under the data directory, in a directory named after this one, with
    /// what a name cannot hold written as `%` and its code.
    fn kept(&self) -> PathBuf {
        let name: String = text(self.0.path())
            .chars()
            .map(|ch| match ch {
                '/' => "%2F".to_owned(),
                plain => plain.to_string(),
            })
            .collect();
        self.data_dir().join("sessions").join(name)
    }

    /// What the terminal of a session showed when it was stopped.
    fn terminal_file(&self, session: &SessionId) -> PathBuf {
        self.kept().join(format!("{session}.terminal"))
    }

    /// Writes a program named like an agent, which shows what it was started
    /// with and then repeats what it is sent. Returns its path.
    fn fake_agent(&self) -> String {
        self.fake_agent_named("claude")
    }

    fn fake_agent_named(&self, name: &str) -> String {
        text(&write_program(
            &self.0.path().join("bin").join(name),
            FAKE_AGENT,
        ))
    }

    /// Git without the configuration of whoever runs the tests, and that
    /// does not look for a repository above the directory of the test.
    fn git(&self) -> GitCli {
        GitCli::default()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", self.0.path())
    }

    /// Where a stand-in for `gh` is, once written.
    fn fake_gh(&self) -> PathBuf {
        self.0.path().join("bin").join("gh")
    }

    fn data_dir(&self) -> PathBuf {
        self.0.path().join("data")
    }

    /// Where a stand-in for the `gypaete` program is, once written.
    fn fake_gypaete(&self) -> PathBuf {
        self.0.path().join("bin").join("gypaete")
    }

    /// What the daemon is told the `gypaete` program is.
    fn program(&self) -> PathBuf {
        let fake = self.fake_gypaete();
        if fake.exists() {
            fake
        } else {
            PathBuf::from(HOOK_PROGRAM)
        }
    }

    /// Makes a repository with one commit on `main`, and returns where it
    /// is, as git names it.
    fn repository(&self, name: &str) -> PathBuf {
        let path = self.0.path().join(name);
        std::fs::create_dir_all(&path).expect("create the repository");
        let path = path.canonicalize().expect("a real path");
        git(&path, &["init", "--quiet", "--initial-branch", "main"]);
        std::fs::write(path.join("README"), "one\n").expect("write a file");
        git(&path, &["add", "README"]);
        git(&path, &["commit", "--quiet", "--message", "first"]);
        path
    }

    /// Where the daemon puts the worktree `name` of a repository.
    fn worktree(&self, repository: &str, name: &str) -> PathBuf {
        let data = self.data_dir().canonicalize().expect("a data directory");
        data.join("worktrees").join(repository).join(name)
    }

    /// Where the settings of the agent of a session are written.
    fn agent_settings(&self, session: &SessionId) -> PathBuf {
        self.0
            .agent_dir(session)
            .expect("a plain identifier")
            .join("claude-settings.json")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.path());
    }
}

/// Writes a script and makes it a program. Returns where it is.
///
/// Written by another process: a file this one wrote could still be open in
/// a child that another test is starting, and a program that is open for
/// writing cannot be run.
fn write_program(path: &Path, script: &str) -> PathBuf {
    use std::io::Write as _;

    let directory = path.parent().expect("a file in a directory");
    std::fs::create_dir_all(directory).expect("create the directory of the program");
    let mut install = Command::new("install")
        .args(["-m", "755", "/dev/stdin"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("install runs");
    install
        .stdin
        .take()
        .expect("its input is a pipe")
        .write_all(script.as_bytes())
        .expect("write the program");
    let installed = install.wait().expect("install ends");
    assert!(installed.success(), "the program could not be written");
    path.to_owned()
}

/// A client that speaks the protocol by hand.
struct TestClient {
    requests: Sender<UnixStream, ClientMessage>,
    messages: Receiver<BufReader<UnixStream>, ServerMessage>,
    next_id: u64,
    /// The events received so far.
    events: Vec<ServerEvent>,
}

impl TestClient {
    fn connect(socket: &Path) -> Self {
        let mut stream = UnixStream::connect(socket).expect("connect to the daemon");
        stream
            .set_read_timeout(Some(PATIENCE))
            .expect("set a read timeout");
        handshake::connect(&mut stream, Protocol::Client, "test client").expect("handshake");
        let reading = stream.try_clone().expect("clone the socket");
        Self {
            requests: Sender::new(stream),
            messages: Receiver::new(BufReader::new(reading)),
            next_id: 1,
            events: Vec::new(),
        }
    }

    /// Sends a request that expects no reply.
    fn send(&mut self, request: ClientRequest) {
        self.requests
            .send(&ClientMessage { id: 0, request })
            .expect("send to the daemon");
    }

    /// Sends a request and returns the identifier its reply will carry.
    fn ask(&mut self, request: ClientRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.requests
            .send(&ClientMessage { id, request })
            .expect("send to the daemon");
        id
    }

    /// Waits for the reply to request `id`, keeping the events that arrive
    /// before it.
    fn reply_to(&mut self, id: u64) -> ServerReply {
        loop {
            match self.messages.receive().expect("a message from the daemon") {
                ServerMessage::Reply { to, reply } => {
                    assert_eq!(to, id, "a reply to another request: {reply:?}");
                    return reply;
                }
                ServerMessage::Event(event) => self.events.push(event),
                ServerMessage::Unknown => {}
            }
        }
    }

    fn request(&mut self, request: ClientRequest) -> ServerReply {
        let id = self.ask(request);
        self.reply_to(id)
    }

    fn expect_ok(&mut self, request: ClientRequest) {
        let reply = self.request(request);
        assert_eq!(reply, ServerReply::Ok);
    }

    fn expect_error(&mut self, request: ClientRequest) -> ErrorReply {
        match self.request(request) {
            ServerReply::Error(error) => error,
            other => panic!("expected an error, got {other:?}"),
        }
    }

    fn list(&mut self) -> Vec<SessionInfo> {
        match self.request(ClientRequest::ListSessions) {
            ServerReply::Sessions(sessions) => sessions,
            other => panic!("expected the sessions, got {other:?}"),
        }
    }

    /// Creates a session running `script` with `sh`.
    fn create(&mut self, script: &str) -> SessionInfo {
        self.try_create(CreateSession {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            cwd: "/".to_owned(),
            size: GridSize::new(40, 6),
            ..CreateSession::default()
        })
        .expect("the session starts")
    }

    /// Starts `program`, which shows its arguments, in a terminal wide
    /// enough to show them on one line.
    fn create_agent(
        &mut self,
        program: &str,
        args: &[&str],
        agent: &str,
    ) -> Result<SessionInfo, ErrorReply> {
        self.try_create(CreateSession {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: "/".to_owned(),
            size: GridSize::new(200, 6),
            agent: agent.to_owned(),
            ..CreateSession::default()
        })
    }

    /// Starts `script` with `sh` in `directory`, in a terminal wide enough
    /// to show a path on one line.
    fn create_at(&mut self, directory: &Path, script: &str) -> SessionInfo {
        self.try_create(CreateSession {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            cwd: text(directory),
            size: GridSize::new(200, 8),
            ..CreateSession::default()
        })
        .expect("the session starts")
    }

    /// Starts `script` with `sh` in the worktree of a branch.
    fn create_in_worktree(
        &mut self,
        worktree: InWorktree,
        script: &str,
    ) -> Result<SessionInfo, ErrorReply> {
        self.try_create(CreateSession {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            cwd: "/".to_owned(),
            size: GridSize::new(200, 8),
            worktree: Some(worktree),
            ..CreateSession::default()
        })
    }

    fn add_repository(&mut self, path: &Path, name: &str) -> Result<RepositoryInfo, ErrorReply> {
        let request = ClientRequest::AddRepository {
            path: text(path),
            name: name.to_owned(),
        };
        match self.request(request) {
            ServerReply::Repository(repository) => Ok(repository),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected the repository, got {other:?}"),
        }
    }

    fn repositories(&mut self) -> Vec<RepositoryInfo> {
        match self.request(ClientRequest::ListRepositories) {
            ServerReply::Repositories(repositories) => repositories,
            other => panic!("expected the repositories, got {other:?}"),
        }
    }

    fn worktrees(&mut self, repository: &str) -> Vec<WorktreeInfo> {
        let request = ClientRequest::ListWorktrees {
            repository: repository.to_owned(),
        };
        match self.request(request) {
            ServerReply::Worktrees(worktrees) => worktrees,
            other => panic!("expected the worktrees, got {other:?}"),
        }
    }

    fn remove_worktree(&mut self, repository: &str, name: &str, force: bool) -> ServerReply {
        self.remove_worktree_closing(repository, name, force, &[])
    }

    fn remove_worktree_closing(
        &mut self,
        repository: &str,
        name: &str,
        force: bool,
        close: &[SessionId],
    ) -> ServerReply {
        self.request(ClientRequest::RemoveWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
            force,
            close: close.to_vec(),
            delete_branch: false,
            finished_at: String::new(),
        })
    }

    /// Attaches to a session and reads its screen until `done`.
    fn screen(&mut self, session: &SessionId, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        self.attach(session);
        let mut screen = Snapshot::default();
        self.frames_until(session, &mut screen, done);
        screen
    }

    /// Waits for the program of a session to end, and returns how.
    fn exit(&mut self, session: &SessionId) -> Exit {
        self.attach(session);
        loop {
            let listed = self.list();
            let listed = listed
                .iter()
                .find(|listed| listed.id == *session)
                .expect("the session is listed");
            if let Some(exit) = listed.exit {
                return exit;
            }
            self.event(
                |event| matches!(event, ServerEvent::SessionChanged(info) if info.id == *session),
            );
        }
    }

    /// Waits until the program of a session that was just created has
    /// given it `title`, as a client that subscribed hears it. A program
    /// can be that quick that the session was created with it.
    fn titled(&mut self, session: &SessionInfo, title: &str) {
        if session.title == title {
            return;
        }
        self.event(|event| {
            matches!(
                event,
                ServerEvent::SessionChanged(info) if info.id == session.id && info.title == title
            )
        });
    }

    /// Reports an event of the agent of a session.
    fn report(&mut self, session: &SessionId, event: AgentEvent) {
        self.expect_ok(ClientRequest::AgentEvent {
            session: session.clone(),
            event,
            takes_note: false,
        });
    }

    /// Waits for a session to be announced with this status.
    fn status(&mut self, session: &SessionId, status: Status) -> SessionInfo {
        let event = self.event(|event| {
            matches!(
                event,
                ServerEvent::SessionChanged(info) if info.id == *session && info.status == status
            )
        });
        match event {
            ServerEvent::SessionChanged(info) => *info,
            other => unreachable!("{other:?}"),
        }
    }

    fn try_create(&mut self, create: CreateSession) -> Result<SessionInfo, ErrorReply> {
        match self.request(ClientRequest::CreateSession(create)) {
            ServerReply::Session(session) => Ok(*session),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected the session, got {other:?}"),
        }
    }

    /// Starts a stopped session again, in a terminal wide enough to show
    /// a command on one line and tall enough for two runs of a program.
    fn start_again(&mut self, session: &SessionId) -> Result<SessionInfo, ErrorReply> {
        self.start_again_with(session, Vec::new())
    }

    fn start_again_with(
        &mut self,
        session: &SessionId,
        env: Vec<(String, String)>,
    ) -> Result<SessionInfo, ErrorReply> {
        let start = StartSession {
            env,
            size: GridSize::new(200, 16),
            cell_pixels: (8, 16),
            palette: None,
        };
        let request = ClientRequest::StartSession {
            session: session.clone(),
            start,
        };
        match self.request(request) {
            ServerReply::Session(session) => Ok(*session),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected the session, got {other:?}"),
        }
    }

    fn attach(&mut self, session: &SessionId) -> SessionInfo {
        match self.request(ClientRequest::Attach(session.clone())) {
            ServerReply::Session(session) => *session,
            other => panic!("expected the session, got {other:?}"),
        }
    }

    fn type_text(&mut self, session: &SessionId, text: &str) {
        self.send(ClientRequest::Input {
            session: session.clone(),
            input: Input {
                bytes: text.as_bytes().to_vec(),
                report: false,
            },
        });
    }

    /// Asks for the next frame of an attached session and applies it.
    /// Returns whether it was a whole screen.
    fn frame(&mut self, session: &SessionId, screen: &mut Snapshot) -> bool {
        match self.request(ClientRequest::NextFrame(session.clone())) {
            ServerReply::Frame(frame) => {
                frame.apply(screen).expect("the frame applies");
                frame.is_full()
            }
            other => panic!(
                "expected a frame, got {other:?}; the screen shows:\n{}",
                screen.text()
            ),
        }
    }

    fn frames_until(
        &mut self,
        session: &SessionId,
        screen: &mut Snapshot,
        done: impl Fn(&Snapshot) -> bool,
    ) {
        while !done(screen) {
            self.frame(session, screen);
        }
    }

    /// Reads until an event satisfies `wanted`, and returns it.
    fn event(&mut self, wanted: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
        loop {
            if let Some(found) = self.events.iter().position(&wanted) {
                return self.events.remove(found);
            }
            match self.messages.receive().expect("a message from the daemon") {
                ServerMessage::Event(event) => self.events.push(event),
                ServerMessage::Reply { to, reply } => {
                    panic!("an unexpected reply to request {to}: {reply:?}")
                }
                ServerMessage::Unknown => {}
            }
        }
    }
}

#[test]
fn a_session_is_created_listed_attached_and_typed_into() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), []);

    let session = client.create("printf 'hello\\r\\n'; cat");
    assert_eq!(session.id, SessionId::new("1"));
    assert_eq!(session.program, "sh");
    assert_eq!(session.cwd, "/");
    assert_eq!(session.size, GridSize::new(40, 6));
    assert_eq!(session.exit, None);
    assert_eq!(client.list(), std::slice::from_ref(&session));

    assert_eq!(client.attach(&session.id), session);
    let mut screen = Snapshot::default();
    assert!(
        client.frame(&session.id, &mut screen),
        "the first frame is full"
    );
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(0) == "hello"
    });

    client.type_text(&session.id, "abc");
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(1) == "abc"
    });
}

#[test]
fn lines_are_read_by_clients_that_are_attached() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let session = client.create(concat!(
        r"i=0; while [ $i -lt 30 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        "cat",
    ));
    let read = |first| ClientRequest::ReadLines {
        session: session.id.clone(),
        read: ReadLines {
            numbering: 1,
            first,
            count: 2,
        },
    };
    let error = client.expect_error(read(0));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(error.message, "not attached to session 1");

    client.attach(&session.id);
    let mut screen = Snapshot::default();
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(4) == "line 29"
    });
    assert_eq!(screen.lines.map(|lines| lines.numbering), Some(1));

    // Several at once, each answered with its own, while a frame is waited
    // for.
    let frame = client.ask(ClientRequest::NextFrame(session.id.clone()));
    let asked: Vec<u64> = [4, 12, 1000].map(|first| client.ask(read(first))).into();
    let mut answers = asked.into_iter().map(|id| match client.reply_to(id) {
        ServerReply::Lines(lines) => lines
            .iter()
            .map(|line| line.cells.iter().collect::<String>())
            .collect::<Vec<_>>(),
        other => panic!("expected lines, got {other:?}"),
    });
    assert_eq!(answers.next(), Some(vec!["line 4".into(), "line 5".into()]));
    assert_eq!(
        answers.next(),
        Some(vec!["line 12".into(), "line 13".into()])
    );
    assert_eq!(answers.next(), Some(vec![]));
    drop(answers);
    client.type_text(&session.id, "x");
    assert!(matches!(client.reply_to(frame), ServerReply::Frame(_)));

    // Those that a session leaves without an answer get one all the same.
    client.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    assert!(matches!(client.request(read(4)), ServerReply::Error(_)));
}

#[test]
fn the_sessions_survive_the_daemon() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();

    // A full-screen program that sets its modes once, then prints far more
    // than a screen; and a second, plain session.
    let agent = client.create(concat!(
        r"printf '\033[?1049h\033[?1000h\033[?1006h\033]2;agent\007'; ",
        r"i=0; while [ $i -lt 3000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"printf '\033[1;32mdone\033[0m'; read -r _; printf '\r\nbye'; read -r _",
    ));
    let shell = client.create("printf 'plain'; cat");

    client.attach(&agent.id);
    let mut before = Snapshot::default();
    client.frames_until(&agent.id, &mut before, |screen| {
        screen.row_text(5) == "done"
    });
    let listed = client.list();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].title, "agent");

    // The daemon goes away. Its clients are disconnected, its sessions are
    // not touched.
    drop(daemon);
    assert!(client.messages.receive().is_err());

    // A new daemon finds both sessions as they are.
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), listed);

    client.attach(&agent.id);
    let mut after = Snapshot::default();
    assert!(client.frame(&agent.id, &mut after));
    assert_eq!(after, before, "the screen is exactly what it was");
    assert!(
        after
            .modes
            .contains(Modes::ALT_SCREEN | Modes::MOUSE_CLICK | Modes::MOUSE_SGR)
    );

    // And they still work.
    client.type_text(&agent.id, "\r");
    client.frames_until(&agent.id, &mut after, |screen| screen.row_text(5) == "bye");
    client.attach(&shell.id);
    let mut screen = Snapshot::default();
    client.frames_until(&shell.id, &mut screen, |screen| {
        screen.row_text(0) == "plain"
    });

    // A session created by the new daemon does not reuse an identifier.
    assert_eq!(client.create("cat").id, SessionId::new("3"));
}

/// What the daemon of `directory` says of itself in the handshake.
fn told(directory: &TestDir) -> Peer {
    let mut stream =
        UnixStream::connect(directory.0.daemon_socket()).expect("connect to the daemon");
    handshake::connect(&mut stream, Protocol::Client, "test client").expect("handshake")
}

/// Which build the daemon of `directory` says it is, in the handshake.
fn build_told(directory: &TestDir) -> String {
    told(directory).build
}

/// Starts hosts as [`ThreadLauncher`] does, where an agent that the daemon
/// starts by itself, by its name alone, is the stand-in of this directory:
/// never the one of whoever runs the tests.
#[derive(Debug)]
struct StandIns(PathBuf);

impl HostLauncher for StandIns {
    fn launch(&self, mut launch: Launch) -> Result<(), String> {
        let program = &mut launch.config.command.program;
        if launch.env.is_none() && program.as_deref() == Some(OsStr::new("claude")) {
            *program = Some(self.0.join("claude").into());
        }
        ThreadLauncher.launch(launch)
    }
}

/// Starts hosts that tell the daemon they are a given build, as the hosts
/// of a `gypaete` of that build do. Those of [`ThreadLauncher`] tell none.
#[derive(Debug)]
struct HostsOfBuild(String);

impl HostLauncher for HostsOfBuild {
    fn launch(&self, mut launch: Launch) -> Result<(), String> {
        launch.config.build.clone_from(&self.0);
        ThreadLauncher.launch(launch)
    }
}

/// Starts hosts as [`ThreadLauncher`] does, and says so only when it is
/// told to: the program of the session runs by then, and the daemon has not
/// heard of its host.
#[derive(Debug)]
struct HeldBack {
    /// Told when a host was started.
    launched: Mutex<mpsc::Sender<()>>,
    /// Receives when the daemon may hear of it.
    go_on: Mutex<mpsc::Receiver<()>>,
}

impl HostLauncher for HeldBack {
    fn launch(&self, launch: Launch) -> Result<(), String> {
        ThreadLauncher.launch(launch)?;
        let launched = self.launched.lock().expect("no test panicked with it");
        launched.send(()).map_err(|error| error.to_string())?;
        let go_on = self.go_on.lock().expect("no test panicked with it");
        go_on
            .recv_timeout(PATIENCE)
            .map_err(|error| error.to_string())
    }
}

#[test]
fn what_an_agent_reports_while_its_session_starts_is_taken_in() {
    let directory = TestDir::new();
    let (launched, was_launched) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel();
    let daemon = Daemon::start(DaemonConfig {
        launcher: Arc::new(HeldBack {
            launched: Mutex::new(launched),
            go_on: Mutex::new(may_go_on),
        }),
        ..directory.config()
    })
    .expect("the daemon starts");
    let agent = directory.fake_agent();

    // The session is asked for: its host is started, its program runs,
    // and the daemon has not heard of the host yet.
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let asked = client.ask(ClientRequest::CreateSession(CreateSession {
        program: agent,
        cwd: "/".to_owned(),
        size: GridSize::new(200, 6),
        agent: "claude".to_owned(),
        ..CreateSession::default()
    }));
    was_launched
        .recv_timeout(PATIENCE)
        .expect("the host is started");

    // Its agent reports already, as the first hook of one does. The
    // report is not refused as one of no session: it waits.
    let session = SessionId::new("1");
    let mut hook = directory.client();
    let reported = hook.ask(ClientRequest::AgentEvent {
        session: session.clone(),
        event: AgentEvent::new(AgentEventKind::Started).conversation("early"),
        takes_note: false,
    });
    // One of a session nobody asked for is refused, and at once.
    let nobody = SessionId::new("7");
    let refused = hook.ask(ClientRequest::AgentEvent {
        session: nobody,
        event: AgentEvent::new(AgentEventKind::Started),
        takes_note: false,
    });
    match hook.reply_to(refused) {
        ServerReply::Error(error) => assert_eq!(error.to_string(), "there is no session 7"),
        other => panic!("expected a refusal, got {other:?}"),
    }

    // The daemon hears of the host: the session is there, then what its
    // agent said of it.
    go_on.send(()).expect("the launcher waits");
    match client.reply_to(asked) {
        ServerReply::Session(created) => {
            assert_eq!(created.id, session);
            assert_eq!(created.status, Status::None);
        }
        other => panic!("expected the session, got {other:?}"),
    }
    assert_eq!(hook.reply_to(reported), ServerReply::Ok);
    client.status(&session, Status::Idle);

    // The conversation it told then is the one it goes on with.
    drop((client, hook, daemon));
    let daemon = directory.start();
    directory.stop_everything(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.start_again(&session).expect("start again");
    client.attach(&session);
    client.screen(&session, |screen| screen.text().contains("--resume early"));
}

#[test]
fn a_daemon_stops_when_asked_and_its_sessions_go_on() {
    let directory = TestDir::new();
    let daemon = directory.start();
    // Served as the process of a daemon serves: until it is asked to stop.
    let serving = thread::spawn(move || daemon.wait());

    let mut client = directory.client();
    let mut other = directory.client();
    let session = client.create("printf 'here'; cat");
    client.attach(&session.id);
    let mut before = Snapshot::default();
    client.frames_until(&session.id, &mut before, |screen| {
        screen.row_text(0) == "here"
    });

    client.expect_ok(ClientRequest::StopDaemon);
    // Every client is hung up on, and by then no daemon is to be found:
    // one that connects again starts the next daemon, it does not meet
    // this one on its way out.
    assert!(other.messages.receive().is_err());
    assert!(!directory.0.daemon_socket().exists());
    assert!(client.messages.receive().is_err());
    serving.join().expect("the daemon stopped");

    // The next daemon finds the session as it was.
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), std::slice::from_ref(&session));
    client.attach(&session.id);
    let mut after = Snapshot::default();
    assert!(client.frame(&session.id, &mut after));
    assert_eq!(after, before);
}

#[test]
fn a_daemon_tells_which_build_of_its_program_it_is() {
    // The program is a file: the daemon says which one, as it is now.
    let directory = TestDir::new();
    let program = write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let build = build_of(&program).expect("a file has a build");
    let _daemon = directory.start();
    assert_eq!(build_told(&directory), build);

    // The file is replaced while the daemon runs, as when the program is
    // built again: the daemon is still the build it was started from.
    std::fs::write(&program, format!("{FAKE_GYPAETE}# built again\n")).expect("write");
    assert_ne!(build_of(&program).expect("a file has a build"), build);
    assert_eq!(build_told(&directory), build);

    // A program that cannot be looked at has no build to tell.
    let directory = TestDir::new();
    let _daemon = directory.start();
    assert_eq!(build_told(&directory), "");
}

#[test]
fn a_daemon_takes_the_place_of_the_one_that_runs() {
    let directory = TestDir::new();
    let program = write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let first_build = build_of(&program).expect("a file has a build");
    let daemon = directory.start();
    let serving = thread::spawn(move || daemon.wait());
    assert_eq!(told(&directory).replaced, [""; 0]);

    let mut client = directory.client();
    let session = client.create("printf 'here'; cat");
    client.attach(&session.id);
    let mut before = Snapshot::default();
    client.frames_until(&session.id, &mut before, |screen| {
        screen.row_text(0) == "here"
    });

    // The program is built again, and a daemon of that build takes the
    // place: it is the one that asks the other to stop, and it is ready
    // when it is returned.
    std::fs::write(&program, format!("{FAKE_GYPAETE}# built again\n")).expect("write");
    let second_build = build_of(&program).expect("a file has a build");
    let second = directory.replace();
    assert!(client.messages.receive().is_err());
    serving.join().expect("the first daemon stopped");
    let peer = told(&directory);
    assert_eq!(peer.build, second_build);
    assert_eq!(peer.replaced, [first_build.as_str()]);

    // It has the session as it was.
    let mut client = directory.client();
    assert_eq!(client.list(), std::slice::from_ref(&session));
    client.attach(&session.id);
    let mut after = Snapshot::default();
    assert!(client.frame(&session.id, &mut after));
    assert_eq!(after, before);

    // The same build started again replaced nothing more than the one
    // before it did.
    let serving = thread::spawn(move || second.wait());
    let third = directory.replace();
    serving.join().expect("the second daemon stopped");
    let peer = told(&directory);
    assert_eq!(peer.build, second_build);
    assert_eq!(peer.replaced, [first_build.as_str()]);

    // A daemon hands what it replaced to the next: the last one first.
    std::fs::write(&program, format!("{FAKE_GYPAETE}# and built again\n")).expect("write");
    let third_build = build_of(&program).expect("a file has a build");
    let serving = thread::spawn(move || third.wait());
    let _fourth = directory.replace();
    serving.join().expect("the third daemon stopped");
    let peer = told(&directory);
    assert_eq!(peer.build, third_build);
    assert_eq!(peer.replaced, [second_build.as_str(), first_build.as_str()]);
    assert_eq!(directory.client().list(), [session]);

    // With no daemon to replace, one is started, which replaced none.
    let directory = TestDir::new();
    write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let _daemon = directory.replace();
    assert_eq!(told(&directory).replaced, [""; 0]);
}

#[test]
fn a_client_that_is_hung_up_on_starts_no_daemon_before_the_one_that_was_asked_for() {
    let directory = TestDir::new();
    let program = write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let daemon = directory.start();
    let serving = thread::spawn(move || daemon.wait());

    // A client of another program. When it is hung up on, it starts the
    // daemon of its own program, as a client that finds no daemon does.
    let mut client = directory.client();
    let other = write_program(
        &directory.0.path().join("other").join("gypaete"),
        FAKE_GYPAETE,
    );
    let its_daemon = DaemonConfig {
        program: other,
        ..directory.config()
    };
    let hung_up = thread::spawn(move || {
        assert!(client.messages.receive().is_err());
        Daemon::start(its_daemon).map(|_| ())
    });

    // The daemon that takes the place holds the lock on starting from
    // before the other one is asked to stop: the daemon of that client
    // waits for it, and then finds it ready.
    let _replacement = directory.replace();
    serving.join().expect("the first daemon stopped");
    assert!(matches!(
        hung_up.join().expect("the client ended"),
        Err(DaemonError::AlreadyRunning)
    ));
    assert_eq!(
        build_told(&directory),
        build_of(&program).expect("a file has a build")
    );
}

#[test]
fn a_daemon_says_which_sessions_have_a_host_of_another_build() {
    // A daemon that cannot look at its program has no build of its own to
    // compare the host of a session with.
    let directory = TestDir::new();
    let _daemon = directory.start();
    assert!(!directory.client().create("cat").host_is_another_build);

    let directory = TestDir::new();
    let program = write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let hosts_of = |build: String| DaemonConfig {
        launcher: Arc::new(HostsOfBuild(build)),
        ..directory.config()
    };
    let first_build = build_of(&program).expect("a file has a build");
    let daemon = Daemon::start(hosts_of(first_build)).expect("the daemon starts");
    let serving = thread::spawn(move || daemon.wait());
    let mut client = directory.client();
    let first = client.create("cat");
    assert!(!first.host_is_another_build);

    // The program is built again and its daemon replaced. The session
    // keeps its host, which is the build before; one that is started now
    // gets a host of the build of the daemon.
    std::fs::write(&program, format!("{FAKE_GYPAETE}# built again\n")).expect("write");
    let second_build = build_of(&program).expect("a file has a build");
    let daemon = Daemon::replace(hosts_of(second_build)).expect("the daemon is replaced");
    serving.join().expect("the first daemon stopped");
    let mut client = directory.client();
    let second = client.create("cat");
    assert!(!second.host_is_another_build);
    let others = |client: &mut TestClient| -> Vec<(SessionId, bool)> {
        client
            .list()
            .into_iter()
            .map(|session| (session.id, session.host_is_another_build))
            .collect()
    };
    assert_eq!(
        others(&mut client),
        [(first.id.clone(), true), (second.id.clone(), false)]
    );

    // It is still said of what that host reports afterwards.
    client.attach(&first.id);
    client.send(ClientRequest::Resize {
        session: first.id.clone(),
        resize: Resize {
            size: GridSize::new(50, 10),
            cell_pixels: (0, 0),
        },
    });
    let changed = client.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info) if info.size == GridSize::new(50, 10))
    });
    let ServerEvent::SessionChanged(info) = changed else {
        unreachable!("the event that was waited for");
    };
    assert!(info.host_is_another_build);

    // A host that tells no build is too old to tell: it is another one.
    let serving = thread::spawn(move || daemon.wait());
    let _daemon = directory.replace();
    serving.join().expect("the second daemon stopped");
    let mut client = directory.client();
    let third = client.create("cat");
    assert!(third.host_is_another_build);
    assert_eq!(
        others(&mut client),
        [(first.id, true), (second.id, false), (third.id, true)]
    );
}

#[test]
fn everything_stops_when_a_client_asks_for_it() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let serving = thread::spawn(move || daemon.wait());
    let mut client = directory.client();
    let first = client.create("cat");
    let second = client.create("cat");
    let host_of = |session: &SessionInfo| {
        directory
            .0
            .host_socket(&session.id)
            .expect("a session has a socket")
    };
    assert!(host_of(&first).exists() && host_of(&second).exists());
    // A client that only watches, as a window does.
    let mut watcher = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);

    let quit = client.ask(ClientRequest::Quit);
    // From then on no session is started, whatever happens first.
    let refused = client.ask(ClientRequest::CreateSession(CreateSession {
        program: "cat".to_owned(),
        cwd: "/".to_owned(),
        size: GridSize::new(40, 6),
        ..CreateSession::default()
    }));
    // Nor is one started again.
    let again = client.ask(ClientRequest::StartSession {
        session: first.id.clone(),
        start: StartSession::default(),
    });

    // Whoever watches is told before anything of it shows: a client that
    // starts a daemon when it is hung up on knows not to.
    let mut heard = Vec::new();
    while heard.len() < 3 {
        match watcher.messages.receive().expect("an event") {
            ServerMessage::Event(event) => heard.push(event),
            other => panic!("expected an event, got {other:?}"),
        }
    }
    assert_eq!(heard[0], ServerEvent::Quitting);
    // The sessions are not removed: they are stopped, and still there.
    let mut stopped: Vec<(SessionId, bool)> = heard
        .split_off(1)
        .into_iter()
        .map(|event| match event {
            ServerEvent::SessionChanged(info) => (info.id, info.stopped),
            other => panic!("expected a session to change, got {other:?}"),
        })
        .collect();
    stopped.sort();
    assert_eq!(
        stopped,
        [(first.id.clone(), true), (second.id.clone(), true)]
    );

    // Answered once the hosts have ended, and then the daemon stops.
    let ServerReply::Error(error) = client.reply_to(refused) else {
        panic!("a session was started while everything was stopping");
    };
    assert_eq!(error.code, ErrorCode::Failed);
    let ServerReply::Error(error) = client.reply_to(again) else {
        panic!("a session was started again while everything was stopping");
    };
    assert_eq!(error.code, ErrorCode::Failed);
    assert_eq!(client.reply_to(quit), ServerReply::Ok);
    serving.join().expect("the daemon stopped");
    assert!(watcher.messages.receive().is_err());

    // No host is left for the next daemon to find, and it lists the
    // sessions all the same: stopped, and otherwise as they were.
    assert!(!host_of(&first).exists() && !host_of(&second).exists());
    let _daemon = directory.start();
    let listed = directory.client().list();
    assert_eq!(listed.len(), 2);
    for (listed, session) in listed.iter().zip([&first, &second]) {
        assert!(listed.stopped);
        assert_eq!(listed.id, session.id);
        assert_eq!(listed.program, "sh");
        assert_eq!(listed.args, ["-c", "cat"]);
        assert_eq!(listed.cwd, "/");
        assert_eq!(listed.created_unix_ms, session.created_unix_ms);
        assert_eq!((listed.pid, listed.exit), (0, None));
    }

    // With no session, there is only the daemon to stop.
    let directory = TestDir::new();
    let daemon = directory.start();
    let serving = thread::spawn(move || daemon.wait());
    directory.client().expect_ok(ClientRequest::Quit);
    serving.join().expect("the daemon stopped");
}

#[test]
fn a_stopped_session_is_started_again_from_what_its_terminal_showed() {
    let directory = TestDir::new();
    write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let daemon = directory.start();
    let mut client = directory.client();
    let session = client.create_at(Path::new("/"), r"printf 'first run\r\n'; exec cat");
    client.screen(&session.id, |screen| screen.row_text(0) == "first run");
    assert!(
        !directory.terminal_file(&session.id).exists(),
        "nothing is kept of a terminal while its session runs"
    );
    directory.stop_everything(daemon);
    assert!(directory.terminal_file(&session.id).exists());

    let daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let listed = client.list();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].stopped);

    // Nothing can be asked of its terminal: it has none.
    let error = client.expect_error(ClientRequest::Attach(session.id.clone()));
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(error.message.contains("stopped"), "{}", error.message);
    let error = client.expect_error(ClientRequest::NextFrame(session.id.clone()));
    assert_eq!(error.code, ErrorCode::Failed);

    let started = client.start_again(&session.id).expect("it starts again");
    assert!(!started.stopped);
    assert_eq!(started.id, session.id);
    assert_eq!(started.program, "sh");
    assert_eq!(started.args, session.args);
    assert_eq!(started.created_unix_ms, session.created_unix_ms);
    assert_eq!(started.size, GridSize::new(200, 16));
    assert_ne!(started.pid, 0);
    // It is the same session, which has changed: not another one.
    let event = client.event(|event| {
        matches!(
            event,
            ServerEvent::SessionChanged(_) | ServerEvent::SessionAdded(_)
        )
    });
    assert_eq!(
        event,
        ServerEvent::SessionChanged(Box::new(started.clone()))
    );

    // What the terminal showed is there, and below it a program that is
    // neither a shell nor an agent is only run again when the user says
    // so: `gypaete run-again` is what asks.
    let screen = client.screen(&session.id, |screen| screen.row_text(2) == "first run");
    assert_eq!(screen.row_text(0), "first run");
    assert!(
        screen
            .row_text(1)
            .starts_with("gypaete: run-again -- sh -c printf"),
        "{}",
        screen.row_text(1)
    );

    // Asked of a session that runs, it is the session that is answered.
    let again = client.start_again(&session.id).expect("it runs");
    assert_eq!(again.pid, started.pid);
    assert_eq!(client.list(), [again]);

    // Closed, nothing is kept of it: neither when it runs,
    client.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    assert_eq!(client.list(), []);
    assert!(!directory.terminal_file(&session.id).exists());

    // nor when it is stopped.
    let other = client.create("cat");
    drop(client);
    directory.stop_everything(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    assert_eq!(client.list().len(), 1);
    assert!(directory.terminal_file(&other.id).exists());
    client.expect_ok(ClientRequest::CloseSession(other.id.clone()));
    assert_eq!(
        client.event(|_| true),
        ServerEvent::SessionRemoved(other.id.clone())
    );
    assert_eq!(client.list(), []);
    assert!(!directory.terminal_file(&other.id).exists());
    let error = client.expect_error(ClientRequest::CloseSession(other.id.clone()));
    assert_eq!(error.code, ErrorCode::NotFound);
    let error = client.start_again(&other.id).expect_err("it is gone");
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn an_agent_goes_on_with_its_conversation_and_a_shell_is_a_new_shell() {
    let directory = TestDir::new();
    // No stand-in for `gypaete` here: what starts at once starts without.
    let daemon = directory.start();
    let agent = directory.fake_agent();
    let shell = text(&write_program(
        &directory.0.path().join("bin").join("shell"),
        FAKE_SHELL,
    ));
    let mut client = directory.client();

    let talking = client
        .create_agent(&agent, &["--model", "opus", "Fix the parser."], "")
        .expect("the agent starts");
    let silent = client
        .create_agent(&agent, &["Fix the parser."], "")
        .expect("the agent starts");
    let bare = client
        .create_agent(&agent, &[], "")
        .expect("the agent starts");
    let in_shell = client
        .try_create(CreateSession {
            cwd: "/".to_owned(),
            size: GridSize::new(200, 6),
            env: vec![("SHELL".to_owned(), shell.clone())],
            ..CreateSession::default()
        })
        .expect("the shell starts");
    for session in [&talking, &silent, &bare] {
        client.screen(&session.id, |screen| {
            screen.row_text(2).starts_with("directory: ")
        });
    }
    client.screen(&in_shell.id, |screen| screen.row_text(0) == "a shell in /");
    // One agent says which conversation it is in, then that it is in
    // another: the last one is the one it is in.
    for conversation in ["bd1928a8", "0b47fdcb"] {
        let event = AgentEvent::new(AgentEventKind::Started).conversation(conversation);
        client.report(&talking.id, event);
    }
    client.status(&talking.id, Status::Idle);
    drop(client);
    directory.stop_everything(daemon);

    let _daemon = directory.start();
    let mut client = directory.client();
    let settings = |session: &SessionInfo| directory.agent_settings(&session.id);

    // The agent is started as it was, without its first request, and with
    // its conversation.
    let started = client.start_again(&talking.id).expect("it starts again");
    assert_eq!(started.agent, "claude");
    assert_eq!(started.args, ["--model", "opus", "Fix the parser."]);
    let screen = client.screen(&talking.id, |screen| {
        screen.row_text(5).starts_with("directory: ")
    });
    assert_eq!(
        screen.row_text(0),
        format!(
            "args: --settings {} --model opus Fix the parser.",
            settings(&talking).display()
        )
    );
    assert_eq!(
        screen.row_text(3),
        format!(
            "args: --settings {} --model opus --resume 0b47fdcb",
            settings(&talking).display()
        )
    );
    assert_eq!(screen.row_text(4), format!("session: {}", talking.id));

    // One that never said which conversation it is in is started as it
    // was asked: at once when that makes no request again,
    client.start_again(&bare.id).expect("it starts again");
    let screen = client.screen(&bare.id, |screen| {
        screen.row_text(5).starts_with("directory: ")
    });
    assert_eq!(
        screen.row_text(3),
        format!("args: --settings {}", settings(&bare).display())
    );
    // and otherwise when the user says so, which takes `gypaete`: the
    // session is still stopped when that cannot be run, and says why.
    let error = client.start_again(&silent.id).expect_err("nothing asks");
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(error.message.contains(HOOK_PROGRAM), "{}", error.message);
    let listed = client.list();
    let listed = listed
        .iter()
        .find(|listed| listed.id == silent.id)
        .expect("it is listed");
    assert!(listed.stopped);

    // The shell is the shell of whoever starts the session now.
    let started = client
        .start_again_with(&in_shell.id, vec![("SHELL".to_owned(), shell)])
        .expect("it starts again");
    assert!(!started.stopped);
    let screen = client.screen(&in_shell.id, |screen| screen.row_text(1) == "a shell in /");
    assert_eq!(screen.row_text(0), "a shell in /");
}

#[test]
fn a_session_that_cannot_be_started_again_stays_stopped() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let place = directory.0.path().join("a place");
    std::fs::create_dir_all(&place).expect("create a directory");
    let mut client = directory.client();
    let session = client.create_at(&place, "exec cat");
    drop(client);
    directory.stop_everything(daemon);
    std::fs::remove_dir(&place).expect("remove the directory");

    let _daemon = directory.start();
    let mut client = directory.client();
    // Twice: the first failure leaves nothing that would hold the second.
    for _ in 0..2 {
        let error = client.start_again(&session.id).expect_err("nowhere to run");
        assert_eq!(error.code, ErrorCode::Invalid);
        assert!(
            error.message.contains("is not a directory"),
            "{}",
            error.message
        );
    }
    assert!(client.list()[0].stopped);
}

#[test]
fn a_session_is_kept_from_the_moment_a_daemon_knows_it() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let session = client.create(r"printf 'shown\r\n'; exec cat");
    client.screen(&session.id, |screen| screen.row_text(0) == "shown");
    drop(client);

    // As a daemon from before sessions were kept leaves things: a host
    // that runs, and nothing kept.
    drop(daemon);
    std::fs::remove_dir_all(directory.data_dir().join("sessions")).expect("remove what is kept");
    let daemon = directory.start();
    let listed = directory.client().list();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].stopped);
    assert_eq!(listed[0].created_unix_ms, session.created_unix_ms);
    directory.stop_everything(daemon);

    let _daemon = directory.start();
    let listed = directory.client().list();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].stopped);
    assert_eq!(listed[0].id, session.id);
    assert_eq!(listed[0].args, session.args);
    assert_eq!(listed[0].created_unix_ms, session.created_unix_ms);
}

#[test]
fn a_stopped_session_keeps_the_title_its_program_gave_it() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let session = client.create(r"printf '\033]2;reviewing the parser\007'; exec cat");
    client.titled(&session, "reviewing the parser");
    drop(client);
    directory.stop_everything(daemon);

    // It is how the session is told from another that ran the same thing.
    let _daemon = directory.start();
    let listed = directory.client().list();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].stopped);
    assert_eq!(listed[0].id, session.id);
    assert_eq!(listed[0].title, "reviewing the parser");
    assert_eq!(listed[0].label(), "reviewing the parser");
}

#[test]
fn a_host_that_was_lost_is_found_again_rather_than_doubled() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let session = client.create(r"printf '\033]2;a title\007'; exec cat");
    client.titled(&session, "a title");
    client.attach(&session.id);
    client.type_text(&session.id, "typed before");
    let mut screen = Snapshot::default();
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(0) == "typed before"
    });
    drop(client);
    drop(daemon);

    // A daemon that does not find the host of a session it has kept takes
    // the session for stopped. Here the host runs, out of its sight.
    let socket = directory.0.host_socket(&session.id).expect("a socket");
    let hidden = socket.with_extension("hidden");
    std::fs::rename(&socket, &hidden).expect("hide the socket");
    let _daemon = directory.start();
    let mut client = directory.client();
    let listed = client.list();
    assert!(listed[0].stopped);
    // A daemon that stops writes what it knew of its sessions: the hosts
    // may be told to end at the same moment, as when the machine shuts
    // down.
    assert_eq!(listed[0].title, "a title");
    std::fs::rename(&hidden, &socket).expect("show the socket");

    // Started again, it is that host that is found, with what it shows.
    let started = client.start_again(&session.id).expect("it is found");
    assert_eq!(started.pid, session.pid);
    assert_eq!(started.size, session.size);
    let screen = client.screen(&session.id, |screen| !screen.text().is_empty());
    assert_eq!(screen.row_text(0), "typed before");
}

#[test]
fn identifiers_stay_above_the_sessions_that_are_kept() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.create("cat").id, SessionId::new("1"));
    assert_eq!(client.create("cat").id, SessionId::new("2"));
    drop(client);
    directory.stop_everything(daemon);
    // As after a restart of the machine: the runtime directory is new, and
    // with it the number of the next session.
    std::fs::remove_file(directory.0.session_counter()).expect("remove the counter");

    let _daemon = directory.start();
    let mut client = directory.client();
    let third = client.create(r"printf 'third\r\n'; exec cat");
    assert_eq!(third.id, SessionId::new("3"));
    let listed: Vec<(String, bool)> = client
        .list()
        .into_iter()
        .map(|listed| (listed.id.to_string(), listed.stopped))
        .collect();
    assert_eq!(
        listed,
        [
            ("1".to_owned(), true),
            ("2".to_owned(), true),
            ("3".to_owned(), false)
        ]
    );

    // A new session starts with nothing, whatever a session that had its
    // identifier left: here a file put where its terminal would be kept.
    std::fs::create_dir_all(directory.kept()).expect("create the directory");
    std::fs::write(directory.terminal_file(&SessionId::new("4")), "left\r\n").expect("write");
    let fourth = client.create(r"printf 'fourth\r\n'; exec cat");
    assert_eq!(fourth.id, SessionId::new("4"));
    let screen = client.screen(&fourth.id, |screen| !screen.text().is_empty());
    assert_eq!(screen.row_text(0), "fourth");
}

#[test]
fn two_clients_watch_the_same_session() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut first = directory.client();
    let mut second = directory.client();

    let session = first.create("cat");
    first.attach(&session.id);
    second.attach(&session.id);
    let (mut first_screen, mut second_screen) = (Snapshot::default(), Snapshot::default());
    assert!(first.frame(&session.id, &mut first_screen));

    // What one types, both see; and each starts with a whole screen.
    first.type_text(&session.id, "shared");
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.row_text(0) == "shared"
    });
    assert!(second.frame(&session.id, &mut second_screen));
    second.frames_until(&session.id, &mut second_screen, |screen| {
        screen.row_text(0) == "shared"
    });
    assert_eq!(first_screen, second_screen);
}

#[test]
fn each_client_has_its_own_place_in_the_history() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut first = directory.client();
    let mut second = directory.client();
    // A client that types without watching: a script, for instance.
    let mut passing = directory.client();
    let scroll = |lines| ClientRequest::Scroll {
        session: SessionId::new("1"),
        lines,
    };

    let session = first.create(concat!(
        r"i=1; while [ $i -le 60 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"cat",
    ));
    assert_eq!(session.id, SessionId::new("1"));
    let at_the_end = |screen: &Snapshot| screen.text().contains("line 60");
    let mut first_screen = first.screen(&session.id, at_the_end);
    let mut second_screen = second.screen(&session.id, at_the_end);

    first.send(scroll(7));
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.display_offset == 7
    });
    assert!(!at_the_end(&first_screen));
    let top = first_screen.row_text(0);

    // The other client did not move, and what it types adds two lines
    // without bringing the first one back: it stays on the lines it showed.
    second.type_text(&session.id, "a\r");
    second.frames_until(&session.id, &mut second_screen, |screen| {
        screen.text().matches("\na").count() == 2
    });
    assert_eq!(second_screen.display_offset, 0);
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.display_offset == 9
    });
    assert_eq!(first_screen.row_text(0), top);

    // A client that is not attached has no view: what it types brings
    // nobody back, and it scrolls nothing.
    passing.type_text(&session.id, "b\r");
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.display_offset == 11
    });
    assert_eq!(first_screen.row_text(0), top);
    passing.send(scroll(5));

    // What the first one types brings it back, alone.
    first.type_text(&session.id, "c\r");
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.display_offset == 0 && screen.text().matches("\nc").count() == 2
    });
    second.frames_until(&session.id, &mut second_screen, |screen| {
        screen.text().matches("\nc").count() == 2
    });
    assert_eq!(second_screen.display_offset, 0);
    assert_eq!(first_screen, second_screen);
}

#[test]
fn subscribers_hear_about_sessions() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut actor = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);

    let session = actor.create(r"read -r _; printf '\033]2;working\007'; read -r _; exit 4");
    let added = watcher.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    assert_eq!(added, ServerEvent::SessionAdded(Box::new(session.clone())));

    actor.type_text(&session.id, "\r");
    watcher.event(
        |event| matches!(event, ServerEvent::SessionChanged(info) if info.title == "working"),
    );

    actor.send(ClientRequest::Resize {
        session: session.id.clone(),
        resize: Resize {
            size: GridSize::new(60, 10),
            cell_pixels: (8, 16),
        },
    });
    watcher.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info) if info.size == GridSize::new(60, 10))
    });

    // The program exits: the session stays, marked as exited.
    actor.type_text(&session.id, "\r");
    watcher.event(|event| {
        matches!(
            event,
            ServerEvent::SessionChanged(info) if info.exit == Some(Exit { code: Some(4) })
        )
    });
    assert_eq!(watcher.list()[0].exit, Some(Exit { code: Some(4) }));

    actor.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    let removed = watcher.event(|event| matches!(event, ServerEvent::SessionRemoved(_)));
    assert_eq!(removed, ServerEvent::SessionRemoved(session.id));
    assert_eq!(watcher.list(), []);
}

#[test]
fn bell_and_clipboard_reach_the_attached_clients_only() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut attached = directory.client();
    let mut bystander = directory.client();
    bystander.expect_ok(ClientRequest::Subscribe);

    let session = attached.create(r"read -r _; printf '\007\033]52;c;Y29waWVk\007'; exit");
    attached.attach(&session.id);
    attached.type_text(&session.id, "\r");

    assert_eq!(
        attached.event(|event| matches!(event, ServerEvent::Bell(_))),
        ServerEvent::Bell(session.id.clone())
    );
    assert_eq!(
        attached.event(|event| matches!(event, ServerEvent::ClipboardStore { .. })),
        ServerEvent::ClipboardStore {
            session: session.id.clone(),
            text: "copied".to_owned(),
        }
    );

    // The bystander hears that the program exited, and nothing of the rest.
    bystander
        .event(|event| matches!(event, ServerEvent::SessionChanged(info) if info.exit.is_some()));
    assert!(bystander.events.iter().all(|event| !matches!(
        event,
        ServerEvent::Bell(_) | ServerEvent::ClipboardStore { .. }
    )));
}

#[test]
fn closing_a_session_ends_it_for_everyone() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let mut other = directory.client();

    let session = client.create("cat");
    other.attach(&session.id);
    let mut screen = Snapshot::default();
    other.frame(&session.id, &mut screen);
    // Nothing changes on the screen: this request waits.
    let waiting = other.ask(ClientRequest::NextFrame(session.id.clone()));

    client.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    assert_eq!(client.list(), []);
    assert!(
        !directory
            .0
            .host_socket(&session.id)
            .expect("a plain identifier")
            .exists()
    );

    // The request that was waiting is answered with an error.
    match other.reply_to(waiting) {
        ServerReply::Error(error) => assert_eq!(error.code, ErrorCode::NotFound),
        other => panic!("expected an error, got {other:?}"),
    }
    let error = other.expect_error(ClientRequest::Attach(session.id));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "there is no session 1");
}

#[test]
fn identifiers_are_never_handed_out_twice() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();

    assert_eq!(client.create("cat").id, SessionId::new("1"));
    let second = client.create("cat");
    assert_eq!(second.id, SessionId::new("2"));
    client.expect_ok(ClientRequest::CloseSession(second.id));
    assert_eq!(client.create("cat").id, SessionId::new("3"));

    // Not after a restart either, even though session 3 is closed by then.
    client.expect_ok(ClientRequest::CloseSession(SessionId::new("3")));
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.create("cat").id, SessionId::new("4"));
}

#[test]
fn requests_that_cannot_be_served_say_why() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let nobody = SessionId::new("42");

    let error = client.expect_error(ClientRequest::Unknown);
    assert_eq!(error.code, ErrorCode::Unsupported);

    for request in [
        ClientRequest::Attach(nobody.clone()),
        ClientRequest::NextFrame(nobody.clone()),
        ClientRequest::ReadLines {
            session: nobody.clone(),
            read: ReadLines {
                numbering: 1,
                first: 0,
                count: 1,
            },
        },
        ClientRequest::CloseSession(nobody.clone()),
    ] {
        let error = client.expect_error(request);
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, "there is no session 42");
    }
    // Detaching from a session one is not attached to is not an error, and
    // input for a session that does not exist is dropped.
    client.expect_ok(ClientRequest::Detach(nobody.clone()));
    client.type_text(&nobody, "lost");

    let session = client.create("cat");
    let error = client.expect_error(ClientRequest::NextFrame(session.id.clone()));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(error.message, "not attached to session 1");

    let error = client
        .try_create(CreateSession {
            program: "gypaete-no-such-program".to_owned(),
            cwd: "/".to_owned(),
            ..CreateSession::default()
        })
        .expect_err("the program does not exist");
    assert_eq!(error.code, ErrorCode::Failed);
    assert_eq!(
        error.message,
        "program not found: \"gypaete-no-such-program\""
    );

    let error = client
        .try_create(CreateSession {
            program: "cat".to_owned(),
            cwd: "relative/path".to_owned(),
            ..CreateSession::default()
        })
        .expect_err("the directory is relative");
    assert_eq!(error.code, ErrorCode::Invalid);

    let missing = directory.0.path().join("no-such-directory");
    let error = client
        .try_create(CreateSession {
            program: "cat".to_owned(),
            cwd: text(&missing),
            ..CreateSession::default()
        })
        .expect_err("the directory does not exist");
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(
        error.message,
        format!("{} is not a directory", missing.display())
    );

    // None of this disturbed the daemon.
    assert_eq!(client.list().len(), 1);
}

#[test]
fn detaching_stops_the_frames_and_attaching_again_starts_over() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let session = client.create("cat");

    client.attach(&session.id);
    let mut screen = Snapshot::default();
    assert!(client.frame(&session.id, &mut screen));
    let waiting = client.ask(ClientRequest::NextFrame(session.id.clone()));

    // Detaching answers the request that was waiting.
    let detach = client.ask(ClientRequest::Detach(session.id.clone()));
    match client.reply_to(waiting) {
        ServerReply::Error(error) => assert_eq!(error.code, ErrorCode::Invalid),
        other => panic!("expected an error, got {other:?}"),
    }
    assert_eq!(client.reply_to(detach), ServerReply::Ok);

    client.attach(&session.id);
    assert!(
        client.frame(&session.id, &mut screen),
        "a whole screen again"
    );
}

#[test]
fn there_is_one_daemon_per_directory() {
    let directory = TestDir::new();
    let daemon = directory.start();
    assert!(matches!(
        directory.try_start(),
        Err(DaemonError::AlreadyRunning)
    ));

    // The first one is unharmed, and once it is gone another can start.
    assert_eq!(directory.client().list(), []);
    drop(daemon);
    let _daemon = directory.start();
    assert_eq!(directory.client().list(), []);
}

#[test]
fn what_dead_hosts_left_behind_is_cleaned_up() {
    let directory = TestDir::new();
    directory.0.create().expect("create the directory");
    let hosts = directory.0.hosts();

    // A socket nobody listens on any more, and files that are not ours.
    let stale = hosts.join("7.sock");
    drop(UnixListener::bind(&stale).expect("bind"));
    // Another test can be starting a program at this very moment. Until
    // that program has replaced the copy of this process it starts as, the
    // copy holds the listener too, and the socket still answers: it is
    // only dead once nothing does.
    let deadline = Instant::now() + PATIENCE;
    while UnixStream::connect(&stale).is_ok() {
        assert!(Instant::now() < deadline, "the socket still answers");
        thread::yield_now();
    }
    let foreign: [PathBuf; 2] = [hosts.join("notes.txt"), hosts.join("not a session.sock")];
    for path in &foreign {
        std::fs::write(path, "").expect("write");
    }

    let _daemon = directory.start();
    assert_eq!(directory.client().list(), []);
    assert!(!stale.exists(), "the stale socket is removed");
    for path in &foreign {
        assert!(path.exists(), "{} is left alone", path.display());
    }
}

#[test]
fn a_client_of_the_other_protocol_is_refused() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut stream = UnixStream::connect(directory.0.daemon_socket()).expect("connect");
    let result = handshake::connect(&mut stream, Protocol::Host, "a lost daemon");
    assert!(matches!(
        result,
        Err(gypaete_proto::ProtocolError::Refused(_))
    ));
    assert_eq!(directory.client().list(), []);
}

#[test]
fn a_program_that_ends_at_once_is_known_to_have_exited() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);

    // Many times over: the exit comes before, while or after the daemon
    // takes the session in, and must be heard in all three cases.
    for _ in 0..30 {
        let session = client.create("exit 5");
        let exited = |sessions: &[SessionInfo]| {
            sessions
                .iter()
                .find(|listed| listed.id == session.id)
                .expect("the session is listed")
                .exit
                == Some(Exit { code: Some(5) })
        };
        while !exited(&client.list()) {
            client.event(
                |event| matches!(event, ServerEvent::SessionChanged(info) if info.id == session.id),
            );
        }
        client.expect_ok(ClientRequest::CloseSession(session.id));
    }
}

#[test]
fn an_agent_is_started_with_what_makes_it_report() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();

    // Told from the name of its program, and described by what was asked.
    let session = client
        .create_agent(&agent, &["--continue"], "")
        .expect("the agent starts");
    assert_eq!(session.agent, "claude");
    assert_eq!(session.program, agent);
    assert_eq!(session.args, ["--continue"]);
    assert_eq!(session.status, Status::None);

    // It is given settings that hold the hooks, and the hooks know which
    // session and which daemon they report to.
    let settings = directory.agent_settings(&session.id);
    let written = std::fs::read_to_string(&settings).expect("the settings were written");
    assert!(
        written.contains(&format!("\"command\": \"{HOOK_PROGRAM} hook claude\"")),
        "{written}"
    );
    client.attach(&session.id);
    let mut screen = Snapshot::default();
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(2).starts_with("directory: ")
    });
    assert_eq!(
        screen.row_text(0),
        format!("args: --settings {} --continue", settings.display())
    );
    assert_eq!(screen.row_text(1), format!("session: {}", session.id));
    assert_eq!(
        screen.row_text(2),
        format!("directory: {}", directory.0.path().display())
    );

    // A plain program is told where it runs too, and nothing else changes.
    let plain =
        client.create(r#"printf '%s in %s' "$GYPAETE_SESSION" "$GYPAETE_RUNTIME_DIR"; cat"#);
    assert_eq!(plain.agent, "");
    client.attach(&plain.id);
    let mut screen = Snapshot::default();
    let expected = format!("{} in {}", plain.id, directory.0.path().display());
    client.frames_until(&plain.id, &mut screen, |screen| {
        screen.text().replace('\n', "").starts_with(&expected)
    });
    assert!(!directory.agent_settings(&plain.id).exists());
}

#[test]
fn a_client_chooses_whether_a_program_is_an_agent() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();

    // Not an agent, whatever its name.
    let plain = client
        .create_agent(&agent, &["--continue"], "none")
        .expect("the program starts");
    assert_eq!(plain.agent, "");
    client.attach(&plain.id);
    let mut screen = Snapshot::default();
    client.frames_until(&plain.id, &mut screen, |screen| {
        screen.row_text(0) == "args: --continue"
    });
    assert!(!directory.agent_settings(&plain.id).exists());

    // An agent, whatever its name.
    let wrapper = directory.fake_agent_named("my-agent");
    let named = client
        .create_agent(&wrapper, &["--continue"], "claude")
        .expect("the agent starts");
    assert_eq!(named.agent, "claude");
    assert_eq!(named.args, ["--continue"]);
    client.attach(&named.id);
    let mut screen = Snapshot::default();
    let settings = directory.agent_settings(&named.id);
    client.frames_until(&named.id, &mut screen, |screen| {
        screen.row_text(0) == format!("args: --settings {} --continue", settings.display())
    });

    let error = client
        .create_agent(&agent, &[], "clod")
        .expect_err("not an agent");
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(
        error.message,
        "\"clod\" is not an agent this daemon knows: it knows claude, codex"
    );

    // Settings of the user's own that the hooks cannot be added to: the
    // agent is not started without what was asked for.
    let error = client
        .create_agent(&agent, &["--settings", "{broken"], "")
        .expect_err("unusable settings");
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(
        error
            .message
            .starts_with("the settings given to the agent cannot be read: "),
        "{}",
        error.message
    );

    let sessions: Vec<SessionId> = client.list().into_iter().map(|info| info.id).collect();
    assert_eq!(sessions, [plain.id, named.id]);
}

#[test]
fn what_an_agent_is_doing_is_told_to_who_asks_for_it() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let mut watcher = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let session = client.create("cat").id;
    let told = |reply| match reply {
        ServerReply::Activity(activity) => activity,
        other => panic!("not what the agents are doing: {other:?}"),
    };
    // At first what there is, even nothing.
    let first = told(watcher.request(ClientRequest::NextActivity { seen: 0 }));
    assert_eq!(first.doing, []);

    // Then only once there is something else.
    let next = watcher.ask(ClientRequest::NextActivity { seen: first.number });
    client.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    let active = |doing: &str| AgentEvent::new(AgentEventKind::Active).doing(doing);
    client.report(&session, active("Edits view.rs"));
    let told_now = told(watcher.reply_to(next));
    assert_eq!(
        told_now.doing,
        [(session.clone(), "Edits view.rs".to_owned())]
    );

    // A burst is one answer, for whoever asks after it. The status, which the
    // host keeps, says nothing of it.
    for number in 0..20 {
        client.report(&session, active(&format!("Reads {number}.rs")));
    }
    let seen = told_now.number;
    let last = told(watcher.request(ClientRequest::NextActivity { seen }));
    assert_eq!(last.doing, [(session.clone(), "Reads 19.rs".to_owned())]);
    // It comes from the host, after the answer when the computer is busy.
    let info = client.status(&session, Status::Working);
    assert_eq!(info.status_detail, "");

    // A session that is no more does nothing.
    let next = watcher.ask(ClientRequest::NextActivity { seen: last.number });
    client.expect_ok(ClientRequest::CloseSession(session));
    assert_eq!(told(watcher.reply_to(next)).doing, []);
}

#[test]
fn what_an_agent_reports_reaches_the_clients_and_survives_the_daemon() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let mut watcher = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    let session = client.create("cat").id;
    client.attach(&session);

    client.report(&session, AgentEvent::new(AgentEventKind::Started));
    assert_eq!(watcher.status(&session, Status::Idle).status_detail, "");
    client.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    watcher.status(&session, Status::Working);
    client.report(
        &session,
        AgentEvent::new(AgentEventKind::Blocked).detail("Bash: Run the tests"),
    );
    let waiting = watcher.status(&session, Status::Waiting);
    assert_eq!(waiting.status_detail, "Bash: Run the tests");
    assert!(waiting.status_unix_ms >= waiting.created_unix_ms);
    // Whoever is attached hears it too, subscribed or not.
    assert_eq!(client.status(&session, Status::Waiting), waiting);
    assert_eq!(client.list(), std::slice::from_ref(&waiting));

    let error = client.expect_error(ClientRequest::AgentEvent {
        session: SessionId::new("99"),
        event: AgentEvent::new(AgentEventKind::Started),
        takes_note: false,
    });
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "there is no session 99");

    // The status is kept with the session, not with the daemon.
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), [waiting]);
    client.attach(&session);
    client.report(&session, AgentEvent::new(AgentEventKind::Unblocked));
    client.status(&session, Status::Working);
    client.report(
        &session,
        AgentEvent::new(AgentEventKind::TurnEnded).detail("All tests pass."),
    );
    assert_eq!(
        client.status(&session, Status::Done).status_detail,
        "All tests pass."
    );
}

#[test]
fn the_model_an_agent_says_it_runs_is_told_as_soon_as_it_changes() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        "#!/bin/sh\nexec cat\n",
    ));
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let session = client
        .create_agent(&agent, &[], "")
        .expect("the agent starts")
        .id;
    let model_is = |client: &mut TestClient, model: &str| {
        client.event(|event| {
            matches!(
                event,
                ServerEvent::SessionChanged(info) if info.id == session && info.model == model
            )
        });
    };

    let started = AgentEvent::new(AgentEventKind::Started).model("claude-haiku-5-5");
    client.report(&session, started);
    model_is(&mut client, "claude-haiku-5-5");
    // After `/model`, the status stays what it was and the model is news.
    let active = AgentEvent::new(AgentEventKind::Active);
    client.report(&session, active.clone());
    client.status(&session, Status::Working);
    client.report(&session, active.model("claude-sonnet-5-5"));
    model_is(&mut client, "claude-sonnet-5-5");
    let listed = client.list();
    let listed = listed.iter().find(|listed| listed.id == session);
    assert_eq!(
        listed.map(|listed| listed.model.as_str()),
        Some("claude-sonnet-5-5")
    );
}

#[test]
fn an_agent_is_handed_a_message_only_while_it_is_at_rest() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    // It shows what it is sent, as it is sent.
    let agent = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        "#!/bin/sh\nstty raw -echo\necho ready\nexec cat -v\n",
    ));
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let session = client
        .create_agent(&agent, &[], "")
        .expect("the agent starts")
        .id;
    client.screen(&session, |screen| screen.row_text(0).starts_with("ready"));
    let tell = |besides: &str| ClientRequest::TellAgent {
        session: session.clone(),
        words: "Rename it:".to_owned(),
        besides: besides.to_owned(),
    };

    let refused = |client: &mut TestClient, why: &str| {
        let error = client.expect_error(tell("a.rs"));
        assert_eq!(error.code, ErrorCode::Failed);
        assert!(error.message.ends_with(why), "{}", error.message);
    };
    refused(&mut client, ": nothing is known of what it does");
    client.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&session, Status::Working);
    refused(&mut client, ": it is at work");
    client.report(&session, AgentEvent::new(AgentEventKind::Blocked));
    client.status(&session, Status::Waiting);
    refused(&mut client, ": it waits for an answer");
    client.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    client.status(&session, Status::Done);
    // Between two turns, it is told what it is told; it is not done.
    client.report(
        &session,
        AgentEvent::new(AgentEventKind::TurnEnded)
            .background_tasks(1)
            .detail("in background: Run the tests"),
    );
    let waits = client.status(&session, Status::Working);
    assert_eq!(waits.background_tasks, 1);
    assert_eq!(waits.status_detail, "in background: Run the tests");
    assert!(waits.is_at_rest());
    let error = client.expect_error(tell(&"x".repeat(300 << 10)));
    assert_eq!(error.code, ErrorCode::Invalid);

    client.expect_ok(tell("a.rs, line 3\n+let x = 1;\n"));
    let screen = client.screen(&session, |screen| {
        (0..screen.size.rows).any(|row| screen.row_text(row).contains("^M"))
    });
    let shown: String = (0..screen.size.rows)
        .map(|row| screen.row_text(row).trim().to_owned())
        .collect();
    // Nothing of what was refused was sent.
    assert_eq!(
        shown,
        "readyRename it: ^[[200~a.rs, line 3+let x = 1;^[[201~^M"
    );

    let plain = client.create("cat").id;
    client.report(&plain, AgentEvent::new(AgentEventKind::Started));
    client.status(&plain, Status::Idle);
    let error = client.expect_error(ClientRequest::TellAgent {
        session: plain,
        words: "Hello.".to_owned(),
        besides: String::new(),
    });
    assert!(error.message.ends_with("cannot be handed a message yet"));
}

#[test]
fn what_an_agent_was_started_with_goes_away_with_its_session() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    let kept = client.create_agent(&agent, &[], "").expect("starts").id;
    let closed = client.create_agent(&agent, &[], "").expect("starts").id;
    assert!(directory.agent_settings(&kept).exists());
    assert!(directory.agent_settings(&closed).exists());

    client.expect_ok(ClientRequest::CloseSession(closed.clone()));
    assert!(!directory.0.agent_dir(&closed).expect("plain").exists());
    assert!(directory.agent_settings(&kept).exists());

    // What a session that ended without a daemon left behind is removed by
    // the next daemon; what a running session needs is not.
    drop(daemon);
    let stale = directory.0.agent_dir(&SessionId::new("77")).expect("plain");
    std::fs::create_dir_all(&stale).expect("create");
    std::fs::write(stale.join("claude-settings.json"), "{}").expect("write");
    let _daemon = directory.start();
    assert!(!stale.exists());
    assert!(directory.agent_settings(&kept).exists());
}

fn branch(repository: &str, branch: &str) -> InWorktree {
    InWorktree {
        repository: repository.to_owned(),
        branch: branch.to_owned(),
        base: String::new(),
    }
}

/// What a session shows of where it runs.
const WHERE: &str =
    r#"printf '%s\r\n' "in $PWD" "of $GYPAETE_REPOSITORY" "at $GYPAETE_WORKTREE" end; exec cat"#;

/// What tells a repository on another computer (ADR 0052): a clone has the
/// same first commit, one with a history of its own another one, and a
/// history that merged another has both.
#[test]
fn a_repository_tells_its_first_commits_and_keeps_them() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let first = git(&app, &["rev-parse", "HEAD"]);
    git(
        &app,
        &["commit", "--quiet", "--allow-empty", "--message", "second"],
    );
    let clone = directory.0.path().join("clone");
    git(
        directory.0.path(),
        &["clone", "--quiet", &text(&app), &text(&clone)],
    );
    let other = directory.repository("other");
    // Made in the same second, with the same file: it would be the same
    // commit.
    git(
        &other,
        &["commit", "--quiet", "--amend", "--message", "another first"],
    );
    let empty = directory.0.path().join("empty");
    std::fs::create_dir_all(&empty).expect("create a directory");
    git(&empty, &["init", "--quiet", "--initial-branch", "main"]);

    let added = |client: &mut TestClient, path: &Path| {
        let added = client.add_repository(path, "").expect("added");
        added.first_commits
    };
    assert_eq!(added(&mut client, &app), std::slice::from_ref(&first));
    assert_eq!(added(&mut client, &clone), std::slice::from_ref(&first));
    let others = added(&mut client, &other);
    assert_eq!(others, [git(&other, &["rev-parse", "HEAD"])]);
    // Nothing yet, and nothing to fail on.
    assert_eq!(added(&mut client, &empty), [] as [String; 0]);

    git(&app, &["fetch", "--quiet", &text(&other), "main"]);
    git(
        &app,
        &[
            "merge",
            "--quiet",
            "--allow-unrelated-histories",
            "--message",
            "both",
            "FETCH_HEAD",
        ],
    );
    // What was kept is told: it changes only if the history is written
    // again.
    let listed = client.repositories();
    assert_eq!(listed[0].first_commits, std::slice::from_ref(&first));

    // A list written before they were kept: they are asked once, and kept.
    drop(client);
    directory.stop_everything(daemon);
    let file = directory.data_dir().join("repositories.json");
    let kept = std::fs::read_to_string(&file).expect("the list is there");
    let mut kept: serde_json::Value = serde_json::from_str(&kept).expect("JSON");
    for repository in kept["repositories"].as_array_mut().expect("a list") {
        repository
            .as_object_mut()
            .expect("an object")
            .remove("first_commits");
    }
    std::fs::write(&file, kept.to_string()).expect("write the list");
    let _daemon = directory.start();
    let mut client = directory.client();
    let mut merged = client.repositories()[0].first_commits.clone();
    merged.sort();
    let mut both = vec![first, others[0].clone()];
    both.sort();
    assert_eq!(merged, both);
    let kept = std::fs::read_to_string(&file).expect("the list is there");
    assert!(kept.contains(&others[0]), "{kept}");
}

#[test]
fn repositories_are_added_listed_and_forgotten() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let site = directory.repository("site");
    assert_eq!(client.repositories(), []);

    // From anywhere inside it, and under the name of its directory.
    std::fs::create_dir_all(app.join("src/deep")).expect("create a directory");
    let added = client
        .add_repository(&app.join("src/deep"), "")
        .expect("the repository is added");
    let expected = RepositoryInfo {
        name: "app".to_owned(),
        path: text(&app),
        review: true,
        pull_requests: false,
        first_commits: vec![git(&app, &["rev-parse", "HEAD"])],
    };
    assert_eq!(added, expected);
    // Adding it again changes nothing, and it keeps its name.
    assert_eq!(client.add_repository(&app, ""), Ok(expected.clone()));
    let error = client
        .add_repository(&app, "other")
        .expect_err("it has a name already");
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(
        error.message,
        format!("{} is already known, as app", app.display())
    );

    // A name is given, and no two repositories share one.
    let error = client
        .add_repository(&site, "app")
        .expect_err("the name is taken");
    assert_eq!(
        error.message,
        "another repository is already called app: this one needs another name"
    );
    let error = client
        .add_repository(&site, "my site")
        .expect_err("not a name");
    assert_eq!(error.code, ErrorCode::Invalid);
    let site = client
        .add_repository(&site, "site.v2")
        .expect("the repository is added");
    assert_eq!(site.name, "site.v2");
    assert_eq!(client.repositories(), [expected.clone(), site.clone()]);

    // What is not a repository is refused, with git's own words.
    let outside = directory.0.path().join("outside");
    std::fs::create_dir_all(&outside).expect("create a directory");
    let error = client
        .add_repository(&outside, "")
        .expect_err("not a repository");
    assert_eq!(error.code, ErrorCode::Invalid);
    assert!(
        error
            .message
            .starts_with(&format!("{} is not in a git repository", outside.display())),
        "{}",
        error.message
    );
    let error = client
        .add_repository(Path::new("relative"), "")
        .expect_err("not an absolute path");
    assert_eq!(error.code, ErrorCode::Invalid);

    // The list outlasts the daemon.
    drop(client);
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.repositories(), [expected.clone(), site]);

    // Forgetting one deletes nothing.
    client.expect_ok(ClientRequest::RemoveRepository {
        name: "site.v2".to_owned(),
    });
    assert_eq!(client.repositories(), [expected]);
    assert!(directory.0.path().join("site/README").exists());
    let error = client.expect_error(ClientRequest::RemoveRepository {
        name: "site.v2".to_owned(),
    });
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "no repository is called site.v2");
}

#[test]
fn repositories_are_listed_in_the_order_they_are_given() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut watcher = directory.client();
    let mut client = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    let changed = |event: &ServerEvent| *event == ServerEvent::WorktreesChanged;
    for name in ["one", "two", "three"] {
        let path = directory.repository(name);
        client
            .add_repository(&path, "")
            .expect("the repository is added");
        watcher.event(changed);
    }
    let place = |name: &str, before: &str| ClientRequest::MoveRepository {
        name: name.to_owned(),
        before: before.to_owned(),
    };
    let names = |client: &mut TestClient| -> Vec<String> {
        let repositories = client.repositories();
        repositories.into_iter().map(|known| known.name).collect()
    };

    // Up, down, and to the end. Everybody is told.
    client.expect_ok(place("three", "one"));
    watcher.event(changed);
    assert_eq!(names(&mut client), ["three", "one", "two"]);
    client.expect_ok(place("three", "two"));
    assert_eq!(names(&mut client), ["one", "three", "two"]);
    client.expect_ok(place("one", ""));
    assert_eq!(names(&mut client), ["three", "two", "one"]);
    client.expect_ok(place("two", "two"));
    assert_eq!(names(&mut client), ["three", "two", "one"]);

    // One of them is not known: nothing moves.
    for (request, unknown) in [
        (place("four", "one"), "four"),
        (place("three", "four"), "four"),
    ] {
        let error = client.expect_error(request);
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, format!("no repository is called {unknown}"));
    }

    // The order outlasts the daemon, the worktrees are listed in it, and
    // what is added comes last.
    drop((client, watcher));
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    let four = directory.repository("four");
    client
        .add_repository(&four, "")
        .expect("the repository is added");
    assert_eq!(names(&mut client), ["three", "two", "one", "four"]);
    let listed = client.worktrees("");
    let listed: Vec<&str> = listed.iter().map(|tree| tree.repository.as_str()).collect();
    assert_eq!(listed, ["three", "two", "one", "four"]);
}

#[test]
fn worktrees_are_listed_in_the_order_they_are_given() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let place = |name: &str, before: &str| ClientRequest::MoveWorktree {
        repository: "app".to_owned(),
        name: name.to_owned(),
        before: before.to_owned(),
    };
    let names = |client: &mut TestClient| -> Vec<String> {
        let mut listed = client.worktrees("app").into_iter().map(|tree| tree.name);
        assert_eq!(listed.next().as_deref(), Some(""), "the main one is first");
        listed.collect()
    };
    let make = |client: &mut TestClient, name: &str| {
        let made = client.create_in_worktree(branch("app", name), "exec cat");
        made.expect("the session starts").id
    };

    // A new one goes last, whatever it is called, also when nobody listed
    // those before it.
    let ids = ["tarn", "fix", "moss"].map(|name| make(&mut client, name));
    assert_eq!(names(&mut client), ["tarn", "fix", "moss"]);
    // So does one that was made with git.
    let by_hand = directory.0.path().join("by-hand");
    git(
        &app,
        &["worktree", "add", "--quiet", "-b", "aa", &text(&by_hand)],
    );
    assert_eq!(names(&mut client), ["tarn", "fix", "moss", "by-hand"]);

    // Up, down, and to the end. Everybody is told.
    let mut watcher = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    client.expect_ok(place("moss", "tarn"));
    watcher.event(|event| *event == ServerEvent::WorktreesChanged);
    assert_eq!(names(&mut client), ["moss", "tarn", "fix", "by-hand"]);
    client.expect_ok(place("moss", "by-hand"));
    assert_eq!(names(&mut client), ["tarn", "fix", "moss", "by-hand"]);
    client.expect_ok(place("tarn", ""));
    assert_eq!(names(&mut client), ["fix", "moss", "by-hand", "tarn"]);
    client.expect_ok(place("moss", "moss"));
    assert_eq!(names(&mut client), ["fix", "moss", "by-hand", "tarn"]);

    // What is not there, and the main one: nothing moves.
    for request in [place("other", "fix"), place("tarn", "other")] {
        let error = client.expect_error(request);
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, "app has no worktree called other");
    }
    let error = client.expect_error(place("", "fix"));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(names(&mut client), ["fix", "moss", "by-hand", "tarn"]);

    // One that is removed leaves nothing, by Gypaete or with git: made
    // again, it is a new one.
    let kept = || {
        let list = directory.data_dir().join("repositories.json");
        std::fs::read_to_string(list).expect("read the list")
    };
    client.expect_ok(ClientRequest::CloseSession(ids[1].clone()));
    assert_eq!(client.remove_worktree("app", "fix", false), ServerReply::Ok);
    assert!(!kept().contains("\"fix\""), "{}", kept());
    make(&mut client, "fix");
    assert_eq!(names(&mut client), ["moss", "by-hand", "tarn", "fix"]);
    git(&app, &["worktree", "remove", &text(&by_hand)]);
    assert_eq!(names(&mut client), ["moss", "tarn", "fix"]);
    assert!(!kept().contains("by-hand"), "{}", kept());

    // The order outlasts the daemon.
    client.expect_ok(place("fix", "moss"));
    drop((client, watcher));
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(names(&mut client), ["fix", "moss", "tarn"]);
}

#[test]
fn a_repository_without_a_name_is_called_after_its_directory() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();

    // What a name cannot start with is left out, and what it cannot hold is
    // replaced: nobody has to find another name for these.
    let hidden = directory.repository(".nixos-config");
    let added = client
        .add_repository(&hidden.join("."), "")
        .expect("the repository is added");
    assert_eq!(added.name, "nixos-config");
    assert_eq!(added.path, text(&hidden));
    let spaced = directory.repository("my site");
    let added = client
        .add_repository(&spaced, "")
        .expect("the repository is added");
    assert_eq!(added.name, "my-site");

    // A directory of the same name elsewhere: its repository gets a number.
    let other = directory.repository("elsewhere/.nixos-config");
    let added = client
        .add_repository(&other, "")
        .expect("the repository is added");
    assert_eq!(added.name, "nixos-config-2");
    // Asked for again, each keeps the name it has.
    for (path, name) in [(&hidden, "nixos-config"), (&other, "nixos-config-2")] {
        let again = client.add_repository(path, "").expect("it is known");
        assert_eq!(again.name, name);
    }
    let names: Vec<_> = client
        .repositories()
        .into_iter()
        .map(|repository| repository.name)
        .collect();
    assert_eq!(names, ["nixos-config", "my-site", "nixos-config-2"]);

    // A name that is given is taken as it is, or refused: it is not changed
    // into another.
    let third = directory.repository("third");
    let error = client
        .add_repository(&third, ".third")
        .expect_err("not a name");
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(
        error.message,
        "\".third\" cannot be the name of a repository: a name is made of letters, digits, \
         '.', '_' and '-', starts with a letter or a digit and has at most 64 characters"
    );
    let error = client
        .add_repository(&third, "my-site")
        .expect_err("the name is taken");
    assert_eq!(
        error.message,
        "another repository is already called my-site: this one needs another name"
    );

    // The name is what worktrees are filed under, and what a task names.
    let session = client
        .create_in_worktree(branch("nixos-config", "fix"), WHERE)
        .expect("the session starts");
    let worktree = directory.worktree("nixos-config", "fix");
    assert_eq!(session.repository, "nixos-config");
    assert_eq!(session.cwd, text(&worktree));
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "fix");
}

#[test]
fn a_session_is_started_in_the_worktree_of_a_branch() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");

    // The branch does not exist: it is created, with a worktree, and the
    // session starts there.
    let session = client
        .create_in_worktree(branch("app", "feat/scroll"), WHERE)
        .expect("the session starts");
    let worktree = directory.worktree("app", "feat-scroll");
    assert_eq!(session.repository, "app");
    assert_eq!(session.worktree, "feat-scroll");
    assert_eq!(session.cwd, text(&worktree));
    assert_eq!(
        (session.program.as_str(), session.args[0].as_str()),
        ("sh", "-c")
    );
    let screen = client.screen(&session.id, |screen| screen.row_text(3) == "end");
    assert_eq!(screen.row_text(0), format!("in {}", worktree.display()));
    assert_eq!(screen.row_text(1), format!("of {}", app.display()));
    assert_eq!(screen.row_text(2), format!("at {}", worktree.display()));
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "feat/scroll");
    assert_eq!(
        git(&worktree, &["rev-parse", "HEAD"]),
        git(&app, &["rev-parse", "HEAD"])
    );

    let listed = client.worktrees("app");
    let summary: Vec<_> = listed
        .iter()
        .map(|worktree| {
            (
                worktree.repository.as_str(),
                worktree.name.as_str(),
                worktree.path.as_str(),
                worktree.branch.as_str(),
                worktree.missing,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("app", "", text(&app).as_str(), "main", false),
            (
                "app",
                "feat-scroll",
                text(&worktree).as_str(),
                "feat/scroll",
                false
            ),
        ]
    );
    assert_eq!(listed[0].head, listed[1].head);
    assert!(!listed[0].head.is_empty());
    // Asked by a path inside it, or for every repository: the same.
    assert_eq!(client.worktrees(&text(&worktree)), listed);
    assert_eq!(client.worktrees(""), listed);

    // The branch has a worktree now: a second session joins the first, and
    // the repository can be told from the directory the request comes with.
    let second = client
        .try_create(CreateSession {
            program: "cat".to_owned(),
            cwd: text(&app),
            worktree: Some(branch("", "feat/scroll")),
            ..CreateSession::default()
        })
        .expect("the session starts");
    assert_eq!(second.cwd, session.cwd);
    assert_eq!(second.worktree, "feat-scroll");
    assert_eq!(client.worktrees("app").len(), 2);
    // So does one that asks for the branch of the main working tree.
    let main = client
        .create_in_worktree(branch("app", "main"), "exec cat")
        .expect("the session starts");
    assert_eq!(
        (main.repository.as_str(), main.worktree.as_str()),
        ("app", "")
    );
    assert_eq!(main.cwd, text(&app));

    // A session that is only given a directory is told where that is.
    std::fs::create_dir_all(worktree.join("src")).expect("create a directory");
    let inside = client.create_at(&worktree.join("src"), WHERE);
    assert_eq!(
        (inside.repository.as_str(), inside.worktree.as_str()),
        ("app", "feat-scroll")
    );
    let screen = client.screen(&inside.id, |screen| screen.row_text(3) == "end");
    assert_eq!(screen.row_text(1), format!("of {}", app.display()));
    assert_eq!(screen.row_text(2), format!("at {}", worktree.display()));
    let in_main = client.create_at(&app, "exec cat");
    assert_eq!(
        (in_main.repository.as_str(), in_main.worktree.as_str()),
        ("app", "")
    );
    let elsewhere = client.create_at(Path::new("/"), WHERE);
    assert_eq!(
        (elsewhere.repository.as_str(), elsewhere.worktree.as_str()),
        ("", "")
    );
    let screen = client.screen(&elsewhere.id, |screen| screen.row_text(3) == "end");
    // Outside a repository, the variables are not set.
    assert_eq!(screen.row_text(1), "of");
    assert_eq!(screen.row_text(2), "at");

    // Whoever asks for a session may run in one, and have these variables
    // for itself: they say nothing of the session it asks for.
    let from_a_session = |cwd: &Path| CreateSession {
        program: "sh".to_owned(),
        args: vec!["-c".to_owned(), WHERE.to_owned()],
        cwd: text(cwd),
        env: vec![
            ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
            (REPOSITORY_VARIABLE.to_owned(), "/stale".to_owned()),
            (WORKTREE_VARIABLE.to_owned(), "/stale/tree".to_owned()),
        ],
        size: GridSize::new(200, 8),
        ..CreateSession::default()
    };
    let outside = client
        .try_create(from_a_session(Path::new("/")))
        .expect("the session starts");
    let screen = client.screen(&outside.id, |screen| screen.row_text(3) == "end");
    assert_eq!(screen.row_text(1), "of");
    assert_eq!(screen.row_text(2), "at");
    let inside = client
        .try_create(from_a_session(&worktree))
        .expect("the session starts");
    let screen = client.screen(&inside.id, |screen| screen.row_text(3) == "end");
    assert_eq!(screen.row_text(1), format!("of {}", app.display()));
    assert_eq!(screen.row_text(2), format!("at {}", worktree.display()));
}

#[test]
fn a_new_branch_starts_where_it_is_told() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let first = git(&app, &["rev-parse", "HEAD"]);
    git(
        &app,
        &["commit", "--quiet", "--allow-empty", "--message", "second"],
    );
    git(&app, &["branch", "old", &first]);

    let from = |name: &str, base: &str| InWorktree {
        base: base.to_owned(),
        ..branch("app", name)
    };
    client
        .create_in_worktree(from("earlier", &first), "exec cat")
        .expect("the session starts");
    assert_eq!(
        git(
            &directory.worktree("app", "earlier"),
            &["rev-parse", "HEAD"]
        ),
        first
    );

    // A branch that exists is checked out as it is, and is not moved.
    client
        .create_in_worktree(branch("app", "old"), "exec cat")
        .expect("the session starts");
    assert_eq!(
        git(&directory.worktree("app", "old"), &["rev-parse", "HEAD"]),
        first
    );
    for existing in ["old", "main", "earlier"] {
        let error = client
            .create_in_worktree(from(existing, "main"), "exec cat")
            .expect_err("the branch exists");
        assert_eq!(error.code, ErrorCode::Invalid, "{existing}");
        assert_eq!(
            error.message,
            format!(
                "the branch {existing} exists already: where a branch starts is only said of \
                 one that is created"
            )
        );
    }
}

#[test]
fn a_new_worktree_is_set_up_before_its_program_starts() {
    let directory = TestDir::new();
    write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    // Not committed: the script of the main working tree is the one that
    // runs, and a worktree does not have it.
    let setup = write_program(
        &app.join(".gypaete/setup"),
        concat!(
            "#!/bin/sh\n",
            r#"printf '%s\r\n' "setting up $PWD from $GYPAETE_REPOSITORY for $GYPAETE_SESSION""#,
            "\n",
            r#"[ "$(basename "$PWD")" = broken ] && exit 3"#,
            "\n",
            "touch set-up\n",
        ),
    );

    let in_branch = |name: &str| CreateSession {
        program: agent.clone(),
        args: vec!["--continue".to_owned()],
        cwd: "/".to_owned(),
        size: GridSize::new(250, 8),
        worktree: Some(branch("app", name)),
        ..CreateSession::default()
    };
    let session = client
        .try_create(in_branch("fix"))
        .expect("the session starts");
    let worktree = directory.worktree("app", "fix");
    // The session is described by what was asked, not by what set it up.
    assert_eq!(session.program, agent);
    assert_eq!(session.args, ["--continue"]);
    assert_eq!(session.agent, "claude");
    assert_eq!(session.cwd, text(&worktree));

    let settings = directory.agent_settings(&session.id);
    let screen = client.screen(&session.id, |screen| {
        screen.row_text(4).starts_with("directory: ")
    });
    assert_eq!(
        screen.row_text(0),
        format!(
            "gypaete: after-setup {} -- {agent} --settings {} --continue",
            setup.display(),
            settings.display()
        )
    );
    assert_eq!(
        screen.row_text(1),
        format!(
            "setting up {} from {} for {}",
            worktree.display(),
            app.display(),
            session.id
        )
    );
    assert_eq!(
        screen.row_text(2),
        format!("args: --settings {} --continue", settings.display())
    );
    assert!(worktree.join("set-up").exists());

    // A worktree is set up once: the next session there starts at once.
    std::fs::remove_file(worktree.join("set-up")).expect("remove what the script left");
    let second = client
        .try_create(in_branch("fix"))
        .expect("the session starts");
    let screen = client.screen(&second.id, |screen| {
        screen.row_text(2).starts_with("directory: ")
    });
    assert!(screen.row_text(0).starts_with("args: --settings "));
    assert!(!worktree.join("set-up").exists());

    // A script that fails is the end of the session: its program does not
    // start in a worktree that is not ready, and what the script said stays.
    let broken = client
        .try_create(in_branch("broken"))
        .expect("the session starts");
    assert_eq!(client.exit(&broken.id), Exit { code: Some(3) });
    let screen = client.screen(&broken.id, |screen| {
        screen.row_text(1).starts_with("setting up ")
    });
    assert_eq!(screen.row_text(2), "");
    assert!(directory.worktree("app", "broken").exists());
}

#[test]
fn a_worktree_is_removed_unless_it_is_in_use_or_holds_work() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let first = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let second = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let worktree = directory.worktree("app", "fix");

    let refused = |reply: ServerReply| match reply {
        ServerReply::Error(error) => error,
        other => panic!("expected a refusal, got {other:?}"),
    };
    // Not while programs run in it, forced or not.
    for force in [false, true] {
        let error = refused(client.remove_worktree("app", "fix", force));
        assert_eq!(error.code, ErrorCode::Failed);
        assert_eq!(
            error.message,
            format!(
                "sessions {}, {} still run in fix: close them first",
                first.id, second.id
            )
        );
    }
    client.expect_ok(ClientRequest::CloseSession(first.id));
    let error = refused(client.remove_worktree("app", "fix", false));
    assert_eq!(
        error.message,
        format!("session {} still runs in fix: close it first", second.id)
    );
    client.expect_ok(ClientRequest::CloseSession(second.id));
    // A session whose program ended does not hold the worktree.
    let ended = client
        .create_in_worktree(branch("app", "fix"), "exit 0")
        .expect("the session starts");
    assert_eq!(client.exit(&ended.id), Exit { code: Some(0) });

    // Nor does one that was started there while the repository was not
    // known, and that was therefore never told of a worktree.
    client.expect_ok(ClientRequest::RemoveRepository {
        name: "app".to_owned(),
    });
    let unaware = client.create_at(&worktree, "exec cat");
    assert_eq!(unaware.worktree, "");
    client.add_repository(&app, "").expect("added again");
    let error = refused(client.remove_worktree("app", "fix", true));
    assert_eq!(
        error.message,
        format!("session {} still runs in fix: close it first", unaware.id)
    );
    client.expect_ok(ClientRequest::CloseSession(unaware.id));

    // Not while it holds work that is not committed, unless forced: git
    // refuses, and its words are passed on.
    std::fs::write(worktree.join("notes"), "not committed\n").expect("write a file");
    let error = refused(client.remove_worktree("app", "fix", false));
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(
        error.message.starts_with("git refused: "),
        "{}",
        error.message
    );
    assert!(worktree.join("notes").exists());
    assert_eq!(client.worktrees("app").len(), 2);

    assert_eq!(client.remove_worktree("app", "fix", true), ServerReply::Ok);
    assert!(!worktree.exists());
    // The directory of the repository's worktrees went with the last one.
    assert!(!worktree.parent().expect("a parent").exists());
    assert_eq!(client.worktrees("app").len(), 1);
    // The branch stays.
    assert_eq!(git(&app, &["branch", "--list", "fix"]), "fix");

    // Neither the main working tree nor what does not exist is removed.
    let error = refused(client.remove_worktree("app", "", true));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(
        error.message,
        "the main working tree of a repository is not removed"
    );
    let error = refused(client.remove_worktree("app", "fix", false));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "app has no worktree called fix");
    let error = refused(client.remove_worktree("nothing", "fix", false));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(app.join("README").exists());
}

#[test]
fn a_worktree_is_not_removed_under_a_stopped_session() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let session = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    drop(client);
    directory.stop_everything(daemon);

    // Nothing runs in the worktree, and the session would start there.
    let _daemon = directory.start();
    let mut client = directory.client();
    let ServerReply::Error(error) = client.remove_worktree("app", "fix", true) else {
        panic!("the worktree of a stopped session was removed");
    };
    assert_eq!(
        error.message,
        format!(
            "session {} is stopped in fix, and would start there again: close it first",
            session.id
        )
    );
    assert!(directory.worktree("app", "fix").is_dir());

    client.expect_ok(ClientRequest::CloseSession(session.id));
    assert_eq!(client.remove_worktree("app", "fix", false), ServerReply::Ok);
    assert!(!directory.worktree("app", "fix").exists());
}

#[test]
fn what_cannot_be_done_with_a_worktree_is_said() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let unknown = directory.repository("unknown");
    client.add_repository(&app, "").expect("added");

    let refused = |client: &mut TestClient, worktree: InWorktree, cwd: &Path| {
        client
            .try_create(CreateSession {
                program: "cat".to_owned(),
                cwd: text(cwd),
                worktree: Some(worktree),
                ..CreateSession::default()
            })
            .expect_err("refused")
    };
    let root = Path::new("/");

    let error = refused(&mut client, branch("nothing", "fix"), root);
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "no repository is called nothing");
    // A repository git knows and the daemon does not.
    let error = refused(&mut client, branch("", "fix"), &unknown);
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(
        error.message,
        format!(
            "the repository at {} is not one Gypaete knows: it has to be added first",
            unknown.display()
        )
    );
    // No repository at all.
    let outside = directory.0.path().join("outside");
    std::fs::create_dir_all(&outside).expect("create a directory");
    let error = refused(&mut client, branch("", "fix"), &outside);
    assert_eq!(error.code, ErrorCode::Invalid);

    // No name at all is not one of them: it asks for a new worktree, which
    // the daemon names.
    for name in ["a b", "-x", "a..b"] {
        let error = refused(&mut client, branch("app", name), root);
        assert_eq!(error.code, ErrorCode::Invalid, "{name:?}");
        assert_eq!(
            error.message,
            format!("{name:?} cannot be the name of a branch")
        );
    }
    let error = refused(
        &mut client,
        InWorktree {
            base: "nowhere".to_owned(),
            ..branch("app", "fix")
        },
        root,
    );
    assert_eq!(error.code, ErrorCode::Failed);
    assert!(
        error.message.starts_with("git refused: "),
        "{}",
        error.message
    );

    // None of it created anything, or started a session.
    assert_eq!(client.worktrees("app").len(), 1);
    assert_eq!(client.list(), []);
    assert_eq!(git(&app, &["branch", "--list"]), "* main");

    // Two branches that would share a directory: the second is told.
    client
        .create_in_worktree(branch("app", "feat/x"), "exec cat")
        .expect("the session starts");
    let error = refused(&mut client, branch("app", "feat-x"), root);
    assert_eq!(error.code, ErrorCode::Failed);
    assert_eq!(
        error.message,
        format!(
            "{} is already a worktree of app, on the branch feat/x",
            directory.worktree("app", "feat-x").display()
        )
    );

    let error = client.expect_error(ClientRequest::ListWorktrees {
        repository: "nothing".to_owned(),
    });
    assert_eq!(error.code, ErrorCode::NotFound);

    // A repository that is no longer where it was is said to be missing,
    // and the others are still listed.
    client.add_repository(&unknown, "gone").expect("added");
    std::fs::remove_dir_all(&unknown).expect("remove the repository");
    let listed = client.worktrees("");
    assert_eq!(listed.len(), 3);
    assert_eq!(
        (listed[2].repository.as_str(), listed[2].missing),
        ("gone", true)
    );
    assert_eq!(listed[2].path, text(&unknown));
    assert!(listed[..2].iter().all(|worktree| !worktree.missing));
}

#[test]
fn subscribers_hear_when_repositories_or_worktrees_change() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut actor = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    let app = directory.repository("app");
    let changed = |event: &ServerEvent| *event == ServerEvent::WorktreesChanged;
    let added = |session: &SessionInfo| {
        let id = session.id.clone();
        move |event: &ServerEvent| matches!(event, ServerEvent::SessionAdded(info) if info.id == id)
    };

    // A repository is added.
    actor
        .add_repository(&app, "")
        .expect("the repository is added");
    watcher.event(changed);

    // Looking changes nothing, and neither does a session that needs no
    // worktree: what would have been said of it comes before the session.
    assert_eq!(actor.worktrees("").len(), 1);
    let plain = actor.create("exec cat");
    watcher.event(added(&plain));
    assert_eq!(watcher.events, []);

    // A worktree is made for a session; a second session finds it there.
    let first = actor
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    watcher.event(added(&first));
    assert_eq!(watcher.events, [ServerEvent::WorktreesChanged]);
    watcher.event(changed);
    let second = actor
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    watcher.event(added(&second));
    assert_eq!(watcher.events, []);

    // A removal that is refused changes nothing; one that is done does.
    assert!(matches!(
        actor.remove_worktree("app", "fix", false),
        ServerReply::Error(_)
    ));
    for session in [&first, &second] {
        actor.expect_ok(ClientRequest::CloseSession(session.id.clone()));
        let id = session.id.clone();
        watcher.event(|event| matches!(event, ServerEvent::SessionRemoved(gone) if *gone == id));
    }
    assert_eq!(watcher.events, []);
    assert_eq!(actor.remove_worktree("app", "fix", false), ServerReply::Ok);
    watcher.event(changed);

    // A worktree that is made for a session that cannot start is there all
    // the same.
    actor
        .try_create(CreateSession {
            program: "gypaete-no-such-program".to_owned(),
            cwd: "/".to_owned(),
            worktree: Some(branch("app", "left")),
            ..CreateSession::default()
        })
        .expect_err("the program does not exist");
    watcher.event(changed);

    // The repository is forgotten.
    actor.expect_ok(ClientRequest::RemoveRepository {
        name: "app".to_owned(),
    });
    watcher.event(changed);
    assert_eq!(watcher.events, []);
    // Whoever did not subscribe heard none of it.
    assert_eq!(actor.events, []);
}

#[test]
fn a_worktree_asked_for_without_a_branch_is_given_a_name() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    // A branch that is there already is not what a new worktree is called.
    let taken: Vec<String> = git(&app, &["branch", "--format=%(refname:short)"])
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(taken, ["main"]);

    let first = client
        .create_in_worktree(branch("app", ""), WHERE)
        .expect("the session starts");
    let second = client
        .create_in_worktree(branch("app", ""), WHERE)
        .expect("the session starts");
    // Each has a worktree of its own, on a new branch of the same name.
    assert_ne!(first.worktree, second.worktree);
    for session in [&first, &second] {
        let name = session.worktree.as_str();
        assert!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "{name:?}"
        );
        let worktree = directory.worktree("app", name);
        assert_eq!(session.repository, "app");
        assert_eq!(session.cwd, text(&worktree));
        assert_eq!(git(&worktree, &["branch", "--show-current"]), name);
        assert_eq!(
            git(&worktree, &["rev-parse", "HEAD"]),
            git(&app, &["rev-parse", "HEAD"])
        );
    }
    let listed: Vec<String> = client
        .worktrees("app")
        .into_iter()
        .map(|worktree| worktree.name)
        .collect();
    assert_eq!(listed.len(), 3);
    assert!(listed.contains(&first.worktree) && listed.contains(&second.worktree));
}

#[test]
fn the_branch_of_a_worktree_is_renamed_under_what_runs_in_it() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let session = client
        .create_in_worktree(branch("app", "marmot"), "exec cat")
        .expect("the session starts");
    let worktree = directory.worktree("app", "marmot");
    watcher.expect_ok(ClientRequest::Subscribe);
    let rename = |worktree: &str, branch: &str| ClientRequest::RenameBranch {
        repository: "app".to_owned(),
        worktree: worktree.to_owned(),
        branch: branch.to_owned(),
    };

    client.expect_ok(rename("marmot", "fix/scroll"));
    watcher.event(|event| *event == ServerEvent::WorktreesChanged);
    // The worktree is where it was, under the name it had: only its branch
    // is called something else.
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "fix/scroll");
    let listed = client.worktrees("app");
    assert_eq!(
        (listed[1].name.as_str(), listed[1].branch.as_str()),
        ("marmot", "fix/scroll")
    );
    assert_eq!(listed[1].path, text(&worktree));
    let still = client.list();
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].id, session.id);
    assert_eq!(still[0].worktree, "marmot");
    assert!(still[0].exit.is_none());
    // The name it has already: nothing to do, and nothing to tell.
    client.expect_ok(rename("marmot", "fix/scroll"));

    // What cannot be done is said, and changes nothing.
    let taken = client.expect_error(rename("marmot", "main"));
    assert_eq!(taken.code, ErrorCode::Failed);
    assert!(taken.message.contains("git refused"), "{}", taken.message);
    let not_a_name = client.expect_error(rename("marmot", "a b"));
    assert_eq!(not_a_name.code, ErrorCode::Invalid);
    assert_eq!(not_a_name.message, "\"a b\" cannot be the name of a branch");
    let main = client.expect_error(rename("", "trunk"));
    assert_eq!(main.code, ErrorCode::Invalid);
    let nowhere = client.expect_error(rename("ibex", "fix"));
    assert_eq!(nowhere.code, ErrorCode::NotFound);
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "fix/scroll");
    assert_eq!(git(&app, &["branch", "--show-current"]), "main");
    assert_eq!(watcher.events, []);
}

#[test]
fn the_agents_that_are_offered_are_chosen_and_subscribers_hear_of_it() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut client = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    // Where two of the agents are installed, as far as this test goes.
    let bin = directory.0.path().join("agents-bin");
    std::fs::create_dir_all(&bin).expect("create a directory");
    for program in ["claude", "vibe"] {
        let path = bin.join(program);
        std::fs::write(&path, "#!/bin/sh\n").expect("write a program");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("set its permissions");
    }
    let agents = |client: &mut TestClient| -> Vec<(String, bool, bool, bool)> {
        let request = ClientRequest::ListAgents { path: text(&bin) };
        match client.request(request) {
            ServerReply::Agents(agents) => agents
                .into_iter()
                .map(|agent| (agent.name, agent.installed, agent.offered, agent.preferred))
                .collect(),
            other => panic!("expected the agents, got {other:?}"),
        }
    };
    let agent = |name: &str, installed: bool, offered: bool, preferred: bool| {
        (name.to_owned(), installed, offered, preferred)
    };

    // Nothing was chosen: what is installed is offered.
    assert_eq!(
        agents(&mut client),
        [
            agent("claude", true, true, true),
            agent("codex", false, false, false),
            agent("opencode", false, false, false),
            agent("vibe", true, true, false),
        ]
    );
    assert_eq!(watcher.events, []);

    client.expect_ok(ClientRequest::SetAgents {
        offered: vec!["vibe".to_owned()],
        preferred: "vibe".to_owned(),
    });
    watcher.event(|event| *event == ServerEvent::AgentsChanged);
    assert_eq!(
        agents(&mut watcher),
        [
            agent("claude", true, false, false),
            agent("codex", false, false, false),
            agent("opencode", false, false, false),
            agent("vibe", true, true, true),
        ]
    );

    // A choice that is refused changes nothing, and nobody is told.
    let refused = client.expect_error(ClientRequest::SetAgents {
        offered: vec!["clod".to_owned()],
        preferred: String::new(),
    });
    assert_eq!(refused.code, ErrorCode::Invalid);
    assert_eq!(agents(&mut client)[3], agent("vibe", true, true, true));
    assert_eq!(watcher.events, []);
}

/// Starts a shell that repeats what it is sent, until its input ends. It
/// is the session of a shell, as a terminal the user opens is.
fn create_shell(client: &mut TestClient, directory: &TestDir, worktree: &str) -> SessionInfo {
    let shell = write_program(&directory.0.path().join("bin").join("shell"), FAKE_SHELL);
    client
        .try_create(CreateSession {
            cwd: "/".to_owned(),
            size: GridSize::new(200, 8),
            env: vec![("SHELL".to_owned(), text(&shell))],
            worktree: (!worktree.is_empty()).then(|| branch("app", worktree)),
            ..CreateSession::default()
        })
        .expect("the shell starts")
}

#[test]
fn a_shell_that_is_left_closes_its_session() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watching = directory.client();
    watching.expect_ok(ClientRequest::Subscribe);
    let mut client = directory.client();
    let shell = create_shell(&mut client, &directory, "");
    client.screen(&shell.id, |screen| screen.row_text(0) == "a shell in /");

    // The end of its input, as Ctrl+D gives it.
    client.type_text(&shell.id, "\u{4}");
    // Nobody hears that its program ended: only that it is gone.
    let told = watching.event(|event| match event {
        ServerEvent::SessionRemoved(id) => *id == shell.id,
        ServerEvent::SessionChanged(info) => info.exit.is_some(),
        _ => false,
    });
    assert_eq!(told, ServerEvent::SessionRemoved(shell.id.clone()));
    assert!(client.list().is_empty());

    // Any other program that ends leaves its last screen to read.
    let program = client.create("echo last words");
    assert_eq!(client.exit(&program.id), Exit { code: Some(0) });
    assert_eq!(client.list().len(), 1);
}

#[test]
fn an_agent_that_is_left_closes_its_session() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut watching = directory.client();
    watching.expect_ok(ClientRequest::Subscribe);
    let mut client = directory.client();
    let agent = directory.fake_agent();
    let left = client.create_agent(&agent, &[], "").expect("it starts");
    client.screen(&left.id, |screen| {
        screen.row_text(2).starts_with("directory: ")
    });
    client.type_text(&left.id, "\u{4}");
    let told = watching.event(|event| match event {
        ServerEvent::SessionRemoved(id) => *id == left.id,
        ServerEvent::SessionChanged(info) => info.id == left.id && info.exit.is_some(),
        _ => false,
    });
    assert_eq!(told, ServerEvent::SessionRemoved(left.id.clone()));

    // What one that was asked to print said is there to be read.
    let printed = client
        .create_agent(&agent, &["-p", "What is this?"], "")
        .expect("it starts");
    client.type_text(&printed.id, "\u{4}");
    assert_eq!(client.exit(&printed.id), Exit { code: Some(0) });

    // So is what one that failed said. An agent that is told to terminate,
    // as when the machine shuts down, ends with a code as well.
    let failing = text(&write_program(
        &directory.0.path().join("failing").join("claude"),
        "#!/bin/sh\necho terminated\nexit 143\n",
    ));
    let failed = client.create_agent(&failing, &[], "").expect("it starts");
    assert_eq!(client.exit(&failed.id), Exit { code: Some(143) });
    let ids: Vec<SessionId> = client.list().into_iter().map(|kept| kept.id).collect();
    assert_eq!(ids, [printed.id, failed.id]);

    // One that runs when everything is stopped comes back.
    let running = client.create_agent(&agent, &[], "").expect("it starts");
    drop((client, watching));
    directory.stop_everything(daemon);
    let _daemon = directory.start();
    let listed = directory.client().list();
    assert!(
        listed
            .iter()
            .any(|listed| listed.id == running.id && listed.stopped),
        "{listed:?}"
    );
}

#[test]
fn a_shell_that_was_not_left_keeps_its_session() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let killed = create_shell(&mut client, &directory, "");
    client.screen(&killed.id, |screen| screen.row_text(0) == "a shell in /");
    let running = create_shell(&mut client, &directory, "");

    // Ended by a signal, as when the machine shuts down.
    let pid = client
        .list()
        .iter()
        .find(|session| session.id == killed.id)
        .expect("it is listed")
        .pid;
    let kill = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("run kill");
    assert!(kill.success());
    assert_eq!(client.exit(&killed.id), Exit { code: None });
    assert_eq!(client.list().len(), 2);

    // Nor does one that is stopped with everything else go away.
    drop(client);
    directory.stop_everything(daemon);
    let _daemon = directory.start();
    let listed = directory.client().list();
    for session in [&killed, &running] {
        assert!(
            listed
                .iter()
                .any(|listed| listed.id == session.id && listed.stopped),
            "{listed:?}"
        );
    }
}

#[test]
fn what_a_failed_setup_said_stays_though_a_shell_was_asked_for() {
    let directory = TestDir::new();
    write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let setup = app.join(".gypaete/setup");
    write_program(&setup, "#!/bin/sh\necho no network\nexit 3\n");

    let broken = create_shell(&mut client, &directory, "fix");
    assert_eq!(client.exit(&broken.id), Exit { code: Some(3) });
    client.screen(&broken.id, |screen| screen.row_text(1) == "no network");

    // In the worktree that is there now, the shell is a shell like another.
    let shell = create_shell(&mut client, &directory, "fix");
    client.screen(&shell.id, |screen| {
        screen.row_text(0).starts_with("a shell in ")
    });
    client.type_text(&shell.id, "\u{4}");
    client.event(|event| *event == ServerEvent::SessionRemoved(shell.id.clone()));
    let left: Vec<SessionId> = client.list().into_iter().map(|left| left.id).collect();
    assert_eq!(left, [broken.id]);
}

#[test]
fn a_worktree_is_removed_with_the_sessions_that_were_agreed_to() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let mut start = |script: &str| {
        client
            .create_in_worktree(branch("app", "fix"), script)
            .expect("the session starts")
            .id
    };
    let stopped = start("exec cat");
    drop(client);
    directory.stop_everything(daemon);

    let _daemon = directory.start();
    let mut client = directory.client();
    let mut start = |script: &str| {
        client
            .create_in_worktree(branch("app", "fix"), script)
            .expect("the session starts")
            .id
    };
    let running = start("exec cat");
    let ended = start("exit 0");
    let elsewhere = client.create("exec cat").id;
    client.exit(&ended);
    let worktree = directory.worktree("app", "fix");
    let message = |reply: ServerReply| match reply {
        ServerReply::Error(error) => error.message,
        other => panic!("expected a refusal, got {other:?}"),
    };

    // One was not agreed to: nothing is closed.
    let some = [stopped.clone(), ended.clone()];
    assert_eq!(
        message(client.remove_worktree_closing("app", "fix", false, &some)),
        format!("session {running} still runs in fix: close it first")
    );
    assert_eq!(client.list().len(), 4);

    // Nor when git would refuse.
    let all = [stopped, running, ended, elsewhere.clone()];
    std::fs::write(worktree.join("notes"), "not committed\n").expect("write a file");
    let refused = message(client.remove_worktree_closing("app", "fix", false, &all));
    assert!(refused.contains("not committed"), "{refused}");
    std::fs::remove_file(worktree.join("notes")).expect("remove the file");
    git(&app, &["worktree", "lock", &text(&worktree)]);
    let refused = message(client.remove_worktree_closing("app", "fix", false, &all));
    assert!(refused.contains("is locked"), "{refused}");
    git(&app, &["worktree", "unlock", &text(&worktree)]);
    assert_eq!(client.list().len(), 4);

    // Those of the worktree go with it, and the one that is elsewhere
    // stays, though it was named.
    assert_eq!(
        client.remove_worktree_closing("app", "fix", false, &all),
        ServerReply::Ok
    );
    assert!(!worktree.exists());
    let left: Vec<SessionId> = client.list().into_iter().map(|left| left.id).collect();
    assert_eq!(left, [elsewhere]);
}

#[test]
fn a_repository_that_moved_is_found_again_with_its_worktrees_and_sessions() {
    let directory = TestDir::new();
    write_program(&directory.fake_gypaete(), FAKE_GYPAETE);
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    std::fs::create_dir(app.join("src")).expect("create a directory");
    client.add_repository(&app, "").expect("added");
    let other = directory.repository("other");
    client.add_repository(&other, "").expect("added");
    let inside = client.create_at(&app.join("src"), "pwd; exec cat").id;
    let attached = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts")
        .id;
    drop(client);
    directory.stop_everything(daemon);
    let new = app.with_file_name("elsewhere");
    std::fs::rename(&app, &new).expect("move the repository");

    let _daemon = directory.start();
    let mut client = directory.client();
    let relocate = |name: &str, path: &str| ClientRequest::RelocateRepository {
        name: name.to_owned(),
        path: path.to_owned(),
    };
    let main = |client: &mut TestClient| {
        client
            .worktrees("")
            .into_iter()
            .find(|worktree| worktree.repository == "app" && worktree.name.is_empty())
            .expect("the repository is listed")
    };
    assert!(main(&mut client).missing);

    // Not where another repository is, nor where none is.
    let error = client.expect_error(relocate("app", &text(&other)));
    assert!(error.message.contains("another repository, other"));
    let error = client.expect_error(relocate("app", "elsewhere"));
    assert_eq!(error.code, ErrorCode::Invalid);
    let error = client.expect_error(relocate("app", &text(directory.0.path())));
    assert!(error.message.contains("is not in a git repository"));
    let error = client.expect_error(relocate("nothing", &text(&new)));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(main(&mut client).missing);

    // Anywhere inside it is enough, and it keeps its name.
    assert_eq!(
        client.request(relocate("app", &text(&new.join("src")))),
        ServerReply::Repository(RepositoryInfo {
            name: "app".to_owned(),
            path: text(&new),
            review: true,
            pull_requests: false,
            first_commits: vec![git(&new, &["rev-parse", "HEAD"])],
        })
    );
    let worktrees = client.worktrees("app");
    assert_eq!(worktrees.len(), 2);
    assert!(worktrees.iter().all(|worktree| !worktree.missing));
    assert_eq!(worktrees[0].path, text(&new));

    // What was stopped there starts again where it is now, and the
    // worktree that was elsewhere did not move.
    assert_eq!(
        client.start_again(&inside).expect("it starts again").cwd,
        text(&new.join("src"))
    );
    assert_eq!(
        client.start_again(&attached).expect("it starts again").cwd,
        text(&directory.worktree("app", "fix"))
    );
}

#[test]
fn a_worktree_is_compared_with_the_main_working_tree() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let compare = |name: &str| ClientRequest::CompareWorktree {
        repository: "app".to_owned(),
        name: name.to_owned(),
    };
    let told = |branch: &str, ahead| {
        ServerReply::Comparison(Comparison {
            branch: branch.to_owned(),
            base: "main".to_owned(),
            ahead,
            review: 0,
            unanswered: Vec::new(),
        })
    };
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];

    assert_eq!(client.request(compare("fix")), told("fix", 0));
    git(&fix, &commit);
    git(&fix, &commit);
    assert_eq!(client.request(compare("fix")), told("fix", 2));
    git(&app, &["merge", "--quiet", "fix"]);
    assert_eq!(client.request(compare("fix")), told("fix", 0));
    // On no branch, what is committed is counted all the same.
    git(&fix, &["checkout", "--quiet", "--detach"]);
    git(&fix, &commit);
    assert_eq!(client.request(compare("fix")), told("", 1));

    assert_eq!(
        client.expect_error(compare("nothing")).code,
        ErrorCode::NotFound
    );
}

#[test]
fn a_repository_is_told_of_at_a_glance() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    git(&app, &["branch", "old"]);
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    git(&fix, &commit);
    git(&fix, &commit);
    // Another message: made in the same second, it would be the same commit.
    git(
        &app,
        &["commit", "--quiet", "--allow-empty", "--message", "other"],
    );
    let mut told = |repository: &str| {
        let request = ClientRequest::ReadOverview {
            repository: repository.to_owned(),
        };
        match client.request(request) {
            ServerReply::Overview(overview) => *overview,
            other => panic!("an overview is expected, not {other:?}"),
        }
    };

    let overview = told("app");
    assert_eq!(overview.repository, "app");
    assert_eq!((overview.branch.as_str(), overview.commits), ("main", 2));
    assert_eq!(overview.days.len(), 84);
    // Yesterday if midnight passed meanwhile.
    assert_eq!(overview.days[82] + overview.days[83], 4);
    let mut branches: Vec<_> = overview
        .branches
        .iter()
        .map(|branch| {
            let worktree = branch.worktree.as_deref();
            let apart = branch.apart.map(|apart| (apart.ahead, apart.behind));
            (branch.name.as_str(), apart, worktree)
        })
        .collect();
    branches.sort_unstable();
    assert_eq!(
        branches,
        [
            ("fix", Some((2, 1)), Some("fix")),
            ("main", Some((0, 0)), Some("")),
            ("old", Some((0, 1)), None),
        ]
    );
    assert_eq!(overview.left_out, 0);
    let readme = overview.readme.expect("it has one");
    assert_eq!((readme.name.as_str(), &*readme.text), ("README", "one\n"));

    // From anywhere inside it, and without one.
    std::fs::remove_file(app.join("README")).expect("remove it");
    let overview = told(&text(&fix));
    assert_eq!(overview.repository, "app");
    assert_eq!(overview.readme, None);

    let nowhere = ClientRequest::ReadOverview {
        repository: "nothing".to_owned(),
    };
    assert_eq!(client.expect_error(nowhere).code, ErrorCode::NotFound);

    // One that has no commit yet.
    let new = directory.0.path().join("new");
    std::fs::create_dir(&new).expect("create a directory");
    git(&new, &["init", "--quiet", "--initial-branch", "main"]);
    client.add_repository(&new, "").expect("added");
    let request = ClientRequest::ReadOverview {
        repository: "new".to_owned(),
    };
    assert_eq!(
        client.request(request),
        ServerReply::Overview(Box::new(Overview {
            repository: "new".to_owned(),
            branch: "main".to_owned(),
            topics: Some(TopicFiles::default()),
            ..Overview::default()
        }))
    );
    // Nor when another branch has one: there is nothing it could be merged in.
    git(&new, &["checkout", "--quiet", "-b", "work"]);
    git(&new, &commit);
    git(&new, &["checkout", "--quiet", "--orphan", "later"]);
    let request = ClientRequest::ReadOverview {
        repository: "new".to_owned(),
    };
    let ServerReply::Overview(overview) = client.request(request) else {
        panic!("an overview is expected");
    };
    assert_eq!((overview.branch.as_str(), overview.commits), ("later", 0));
    let work = &overview.branches[0];
    assert_eq!((work.name.as_str(), work.apart), ("work", None));
    assert!(!work.is_merged());
}

#[test]
fn the_topics_are_those_of_main_and_of_the_branches_that_work_on_them() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let topics = |top: &Path| top.join(".gypaete/topics");
    let write = |top: &Path, name: &str, text: &str| {
        std::fs::create_dir_all(topics(top)).expect("a directory");
        let path = topics(top).join(format!("{name}.md"));
        std::fs::write(path, text).expect("write a file");
    };
    let commit = |top: &Path| {
        git(top, &["add", "--all"]);
        git(top, &["commit", "--quiet", "--message", "topics"]);
    };
    for name in ["fix", "home", "old", "phone"] {
        write(&app, name, &format!("# {name}\n\n- Stage: idea\n"));
    }
    write(&app, "README", "What this folder is.\n");
    std::os::unix::fs::symlink("/etc/passwd", topics(&app).join("link.md")).expect("a link");
    commit(&app);
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "feat/fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "feat-fix");
    let mut told = || {
        let request = ClientRequest::ReadOverview {
            repository: "app".to_owned(),
        };
        let ServerReply::Overview(overview) = client.request(request) else {
            panic!("an overview is expected");
        };
        let topics = overview.topics.expect("they are read");
        let files = topics.files.iter().map(|file| {
            let title = file.text.lines().next().unwrap_or_default();
            format!("{} {}: {title}", file.name, file.branch)
        });
        (files.collect::<Vec<_>>(), topics.left_out)
    };
    // The worktree has the same ones: only main is told of.
    let main = [
        "fix : # fix",
        "home : # home",
        "old : # old",
        "phone : # phone",
    ];
    let main = main.map(str::to_owned).to_vec();
    assert_eq!(told(), (main.clone(), 1));

    // One that main changes meanwhile was not changed by the branch; one the
    // branch changed in passing is left to main; one that main does not have
    // is told; and the one that names the branch is its own. What is not
    // committed counts.
    write(&app, "old", "# old, changed\n\n- Stage: trial\n");
    commit(&app);
    write(&fix, "home", "# home, in passing\n\n- Stage: idea\n");
    write(&fix, "new", "# new\n\n- Stage: idea\n");
    commit(&fix);
    write(
        &fix,
        "phone",
        "# phone, on the branch\n\n- Stage: idea\n- Branch: feat/fix\n",
    );
    let expected = [
        "fix : # fix",
        "home : # home",
        "new feat/fix: # new",
        "old : # old, changed",
        "phone : # phone",
        "phone feat/fix: # phone, on the branch",
    ];
    assert_eq!(told().0, expected);

    // A branch without a worktree is read in its last commit, and is tied by
    // its name.
    git(&fix, &["checkout", "--quiet", "-b", "home"]);
    git(&fix, &["add", "--all"]);
    git(&fix, &["commit", "--quiet", "--message", "home"]);
    git(&fix, &["checkout", "--quiet", "--detach", "main"]);
    let expected = [
        "fix : # fix",
        "home : # home",
        "home home: # home, in passing",
        // Both have it: it is told once.
        "new home: # new",
        "old : # old, changed",
        "phone : # phone",
        "phone feat/fix: # phone, on the branch",
    ];
    let (found, _) = told();
    // `feat/fix` did not commit what it wrote in the topic of the phone.
    let without = |line: &&str| !line.starts_with("phone feat/fix");
    let expected: Vec<&str> = expected.into_iter().filter(without).collect();
    let found: Vec<String> = found
        .into_iter()
        .map(|line| line.replace("new feat/fix", "new home"))
        .collect();
    assert_eq!(found, expected);

    // Once it is merged, main has it all.
    git(&app, &["merge", "--quiet", "home"]);
    assert_eq!(told().0.len(), 5);
}

#[test]
fn what_the_files_of_a_repository_leave_to_its_owner_is_found() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let write = |top: &Path, path: &str, text: &str| {
        let path = top.join(path);
        std::fs::create_dir_all(path.parent().expect("it has one")).expect("a directory");
        std::fs::write(path, text).expect("write a file");
    };
    let record = |title: &str, status: &str| {
        format!("# {title}\n\n- Status: {status}\n\n## Context\n\n**In short.** {title}.\n")
    };
    write(&app, "docs/adr/0001-one.md", &record("One", "Accepted"));
    write(&app, "docs/adr/0002-two.md", &record("Two", "Proposed"));
    write(&app, "docs/adr/0003-three.md", &record("Three", "Proposed"));
    write(&app, "docs/adr/template.md", &record("NNNN", "Proposed"));
    let link = app.join("docs/adr/0009-link.md");
    std::os::unix::fs::symlink("/etc/hostname", link).expect("a link");
    write(
        &app,
        ".gypaete/topics/fix.md",
        "# The fix\n\n- Stage: idea\n- Decide: Accept [two](../../docs/adr/0002-two.md)?\n  \
         Recommended: Yes.\n\nIt is wanted.\n",
    );
    git(&app, &["add", "--all"]);
    git(&app, &["commit", "--quiet", "--message", "records"]);
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let told = |client: &mut TestClient| {
        let request = ClientRequest::ReadDecisions {
            repository: "app".to_owned(),
            other_mains: Vec::new(),
        };
        let ServerReply::Decisions(list) = client.request(request) else {
            panic!("decisions are expected");
        };
        list
    };
    let list = told(&mut client);
    // The link is not followed.
    assert_eq!(list.left_out, 1);
    let two = Decision {
        topic: "fix".to_owned(),
        topic_title: "The fix".to_owned(),
        purpose: "It is wanted.".to_owned(),
        question: "Accept two?".to_owned(),
        document: "docs/adr/0002-two.md".to_owned(),
        record_title: "Two".to_owned(),
        short: "Two.".to_owned(),
        recommended: "Yes.".to_owned(),
        ..Decision::default()
    };
    let three = Decision {
        document: "docs/adr/0003-three.md".to_owned(),
        record_title: "Three".to_owned(),
        short: "Three.".to_owned(),
        ..Decision::default()
    };
    // A record that a topic names is there once.
    let mut found = list.decisions.clone();
    for decision in &mut found {
        // A number that only tells one text from another.
        assert_ne!(std::mem::take(&mut decision.edition), 0);
    }
    assert_eq!(found, [two, three.clone()]);

    let mut read = |worktree: &str, document: &str| {
        client.request(ClientRequest::ReadDecisionDocument(ReadDecisionDocument {
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            document: document.to_owned(),
        }))
    };
    let ServerReply::Document(document) = read("", "docs/adr/0003-three.md") else {
        panic!("the document is expected");
    };
    assert_eq!(document.name, "0003-three.md");
    assert!(document.text.starts_with("# Three"));
    // Nothing else is read that way.
    for other in ["docs/adr/0001-one.md", "README", "../secret", ""] {
        let refused = read("", other);
        assert!(
            matches!(refused, ServerReply::Error(_)),
            "{other}: {refused:?}"
        );
    }

    // The branch answers one, takes its line out, and asks another one.
    write(&fix, "docs/adr/0003-three.md", &record("Three", "Accepted"));
    write(&fix, "docs/adr/0002-two.md", &record("Two", "Rejected"));
    write(&fix, "docs/adr/0004-four.md", &record("Four", "Proposed"));
    write(
        &fix,
        ".gypaete/topics/fix.md",
        "# The fix\n\n- Stage: idea\n- Decide: Now?\n\nIt is wanted.\n",
    );
    let list = told(&mut client);
    let asked: Vec<(&str, &str, &str)> = list
        .decisions
        .iter()
        .map(|d| (&*d.question, &*d.document, &*d.worktree))
        .collect();
    assert_eq!(
        asked,
        [("Now?", "", "fix"), ("", "docs/adr/0004-four.md", "fix")]
    );

    // An old copy says nothing of a record that main accepted since.
    git(&fix, &["checkout", "--quiet", "--", "."]);
    write(&app, "docs/adr/0003-three.md", &record("Three", "Accepted"));
    let list = told(&mut client);
    let mut documents = list.decisions.iter().map(|decision| &decision.document);
    assert!(!documents.any(|it| *it == three.document), "{list:?}");
}

fn write_in(top: &Path, path: &str, text: &str) {
    let path = top.join(path);
    std::fs::create_dir_all(path.parent().expect("it has one")).expect("a directory");
    std::fs::write(path, text).expect("write a file");
}

fn commit_all(top: &Path) {
    git(top, &["add", "--all"]);
    git(top, &["commit", "--quiet", "--message", "changes"]);
}

fn decisions(client: &mut TestClient, other_mains: &[String]) -> DecisionList {
    let request = ClientRequest::ReadDecisions {
        repository: "app".to_owned(),
        other_mains: other_mains.to_vec(),
    };
    let ServerReply::Decisions(list) = client.request(request) else {
        panic!("decisions are expected");
    };
    list
}

/// What is asked, or the document of a record, with the worktree it is told
/// from.
fn asked(list: &DecisionList) -> Vec<(&str, &str)> {
    let asked = list.decisions.iter().map(|decision| {
        let what = match decision.question.as_str() {
            "" => decision.document.rsplit('/').next().expect("a name"),
            question => question,
        };
        (what, decision.worktree.as_str())
    });
    asked.collect()
}

fn record(status: &str) -> String {
    format!("# A record\n\n- Status: {status}\n\n## Context\n")
}

#[test]
fn a_branch_settles_what_it_started_from_and_nothing_else() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let topic = |lines: &str, step: &str| {
        format!(
            "# The fix\n\n- Stage: development\n- Branch: other\n{lines}\nIt is wanted.\n\n\
             ## Steps\n\n- [{step}] One\n"
        )
    };
    let file = ".gypaete/topics/fix.md";
    write_in(&app, file, &topic("- Decide: First?\n", " "));
    commit_all(&app);
    client.add_repository(&app, "").expect("added");
    for name in ["fix", "other"] {
        client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
    }
    let (fix, other) = (
        directory.worktree("app", "fix"),
        directory.worktree("app", "other"),
    );
    assert_eq!(asked(&decisions(&mut client, &[])), [("First?", "")]);

    // Main asks something more after the branch changed the file: the branch
    // never heard of it.
    write_in(&fix, file, &topic("- Decide: First?\n", "x"));
    write_in(
        &app,
        file,
        &topic("- Decide: First?\n- Decide: Second?\n", " "),
    );
    commit_all(&app);
    let list = decisions(&mut client, &[]);
    assert_eq!(asked(&list), [("First?", "fix"), ("Second?", "")]);
    assert_eq!(list.settled, Vec::<String>::new());

    // The other branch that works on it asks too, and says more of one.
    let more = "- Decide: First?\n  Recommended: Yes.\n- Decide: Third?\n";
    write_in(&other, file, &topic(more, " "));
    let list = decisions(&mut client, &[]);
    let expected = [("First?", "other"), ("Second?", ""), ("Third?", "other")];
    assert_eq!(asked(&list), expected);
    assert_eq!(list.decisions[0].recommended, "Yes.");

    // A branch takes out what it had, and speaks for main.
    write_in(&fix, file, &topic("", "x"));
    let list = decisions(&mut client, &[]);
    assert_eq!(asked(&list), [("Second?", ""), ("Third?", "other")]);
    assert_eq!(list.settled, ["fix: First?"]);

    // Main settles one that a branch that is behind still has.
    git(&fix, &["checkout", "--quiet", "--", "."]);
    write_in(&other, file, &topic("- Decide: First?\n", "x"));
    write_in(&app, file, &topic("- Decide: Second?\n", " "));
    commit_all(&app);
    assert_eq!(asked(&decisions(&mut client, &[])), [("Second?", "")]);
}

#[test]
fn a_record_waits_whatever_an_unrelated_branch_has() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let (one, two, three) = (
        "docs/adr/0001-one.md",
        "docs/adr/0002-two.md",
        "docs/adr/0003-three.md",
    );
    write_in(&app, one, &record("Draft"));
    write_in(&app, two, &record("Proposed"));
    commit_all(&app);
    client.add_repository(&app, "").expect("added");
    for name in ["old", "next"] {
        client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
    }
    // What was a draft when the branches left is proposed since.
    write_in(&app, one, &record("Proposed"));
    commit_all(&app);
    let list = decisions(&mut client, &[]);
    assert_eq!(asked(&list), [("0002-two.md", ""), ("0001-one.md", "")]);

    // One that a branch makes, and one that it answers.
    let next = directory.worktree("app", "next");
    write_in(&next, three, &record("Proposed"));
    write_in(&next, two, &record("Accepted"));
    commit_all(&next);
    let list = decisions(&mut client, &[]);
    assert_eq!(
        asked(&list),
        [("0003-three.md", "next"), ("0001-one.md", "")]
    );
    assert_eq!(list.settled, [two]);

    // It is answered on a branch made from that one.
    let old = directory.worktree("app", "old");
    git(&old, &["reset", "--quiet", "--hard", "next"]);
    write_in(&old, three, &record("Rejected"));
    assert_eq!(asked(&decisions(&mut client, &[])), [("0001-one.md", "")]);
}

#[test]
fn what_main_settled_since_another_computer_is_said() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let topic = |lines: &str| format!("# The fix\n\n- Stage: idea\n{lines}\nIt is wanted.\n");
    let (file, one) = (".gypaete/topics/fix.md", "docs/adr/0001-one.md");
    write_in(&app, file, &topic("- Decide: First?\n- Decide: Second?\n"));
    write_in(&app, one, &record("Proposed"));
    commit_all(&app);
    client.add_repository(&app, "").expect("added");
    let theirs = git(&app, &["rev-parse", "HEAD"]).trim().to_owned();
    write_in(&app, file, &topic("- Decide: Second?\n"));
    write_in(&app, one, &record("Accepted"));
    commit_all(&app);
    let list = decisions(&mut client, std::slice::from_ref(&theirs));
    assert_eq!(asked(&list), [("Second?", "")]);
    assert_eq!(list.settled, [one, "fix: First?"]);

    // Nothing is said of a commit that is not known, nor of what is none.
    let others = ["0".repeat(theirs.len()), "--help".to_owned(), String::new()];
    assert!(decisions(&mut client, &others).settled.is_empty());
    let ours = git(&app, &["rev-parse", "HEAD"]).trim().to_owned();
    assert!(decisions(&mut client, &[ours]).settled.is_empty());
}

#[test]
fn a_topic_with_thousands_of_decisions_is_told_in_part() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let mut text = format!("# {}\n\n- Stage: idea\n", "t".repeat(2000));
    let mut count = 0;
    while text.len() < 61_000 {
        text.push_str(&format!("- Decide: {count}\n"));
        count += 1;
    }
    text.push_str(&format!("\n{}\n", "p".repeat(2000)));
    write_in(&app, ".gypaete/topics/a.md", &text);
    // Marks that lead nowhere take no time either.
    for (name, mark) in [("b", "]("), ("c", "[](")] {
        let marks = mark.repeat(60_000 / mark.len());
        let text = format!("# T\n\n- Decide: {marks}\n\nWords.\n");
        for number in 0..8 {
            write_in(&app, &format!(".gypaete/topics/{name}{number}.md"), &text);
        }
    }
    write_in(&app, ".gypaete/topics/z.md", "# Z\n\n- Decide: Last?\n");
    client.add_repository(&app, "").expect("added");
    let list = decisions(&mut client, &[]);
    assert_eq!(list.decisions[0].question, "0");
    assert_eq!(asked(&list).last(), Some(&("Last?", "")));
    assert_eq!(list.left_out, count - 20);
}

#[test]
fn a_decision_leads_to_a_document_that_is_there_and_to_no_other() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    for (name, target) in [
        ("a", "docs/a.md%20First%20run%20make%20deploy."),
        ("b", "docs/b.md"),
        ("c", "docs/c.md"),
        ("d", "docs/d.md"),
    ] {
        let text = format!("# T\n\n- Decide: [About {name}?]({target})\n\nWords.\n");
        write_in(&app, &format!(".gypaete/topics/{name}.md"), &text);
    }
    write_in(&app, "docs/a.md", "a");
    write_in(&app, "docs/d.md", "d");
    let link = |to: &str, name: &str| {
        std::os::unix::fs::symlink(to, app.join("docs").join(name)).expect("a link");
    };
    link("../.git/config", "b.md");
    link("/etc/hostname", "c.md");
    client.add_repository(&app, "").expect("added");
    let list = decisions(&mut client, &[]);
    let documents = list.decisions.iter().map(|decision| &*decision.document);
    assert_eq!(documents.collect::<Vec<_>>(), ["", "", "", "docs/d.md"]);
    let read = ReadDecisionDocument {
        repository: "app".to_owned(),
        worktree: String::new(),
        document: "docs/b.md".to_owned(),
    };
    let refused = client.expect_error(ClientRequest::ReadDecisionDocument(read));
    assert_eq!(refused.code, ErrorCode::NotFound);
}

/// Waits until what became of an answer is as expected.
fn wait_for_answer(
    client: &mut TestClient,
    id: u64,
    is_it: impl Fn(&AnswerStep) -> bool,
) -> AnswerStep {
    loop {
        let list = client.request(ClientRequest::Questions(QuestionRequest::List));
        let ServerReply::Questions(list) = list else {
            panic!("the questions are expected");
        };
        let mut answers = list.decided.into_iter();
        let answer = answers.find(|answer| answer.id == id);
        let step = answer.expect("it is there").step;
        if is_it(&step) {
            return step;
        }
        client.event(|event| *event == ServerEvent::QuestionsChanged);
    }
}

#[test]
fn an_answer_to_what_is_written_is_given_once_or_comes_back() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let topic = |recommended: &str| {
        format!("# The fix\n\n- Decide: Which way?\n  Recommended: {recommended}\n\nWords.\n")
    };
    let file = ".gypaete/topics/here.md";
    write_in(&app, file, &topic("Left."));
    commit_all(&app);
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let here = client
        .try_create(CreateSession {
            program: claude,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", "here")),
            ..CreateSession::default()
        })
        .expect("the agent starts")
        .id;
    client.report(&here, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&here, Status::Working);

    let give = |client: &mut TestClient, told: &str| {
        let decision = decisions(client, &[]).decisions.remove(0);
        client.request(ClientRequest::Questions(QuestionRequest::Decide(Box::new(
            AnswerDecision {
                decision,
                elsewhere: false,
                choice: DecisionChoice::Accept,
                words: String::new(),
                to: here.clone(),
                told: told.to_owned(),
                given: false,
            },
        ))))
    };
    let ServerReply::Number(first) = give(&mut client, "I accept: left.") else {
        panic!("it has no number");
    };
    // Another window that has not heard of it yet.
    assert!(matches!(give(&mut client, "Twice"), ServerReply::Error(_)));
    let is_held = |step: &AnswerStep| *step == AnswerStep::Held("its agent is at work".to_owned());
    wait_for_answer(&mut client, first, is_held);

    // It is on disk, and what it is about is written otherwise by the time
    // the agent could be told.
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let there = directory.worktree("app", "here");
    write_in(&there, file, &topic("Right."));
    client.report(&here, AgentEvent::new(AgentEventKind::TurnEnded));
    let is_back = |step: &AnswerStep| matches!(step, AnswerStep::Back(_));
    let back = wait_for_answer(&mut client, first, is_back);
    let changed = AnswerStep::Back("it changed since you read it".to_owned());
    assert_eq!(back, changed);

    // It is answered again, and given at once.
    let ServerReply::Number(second) = give(&mut client, "I accept: right.") else {
        panic!("it has no number");
    };
    wait_for_answer(&mut client, second, |step| *step == AnswerStep::Written);
    let refused = ClientRequest::Questions(QuestionRequest::TakeBackDecision(second));
    client.expect_error(refused);
    let said_in = directory.data_dir().join("worktrees/app/here.asked");
    let deadline = Instant::now() + PATIENCE;
    let said = loop {
        let said = std::fs::read_to_string(&said_in).unwrap_or_default();
        if said.ends_with("\r\n") {
            break said;
        }
        assert!(Instant::now() < deadline, "it was not told: {said:?}");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(said.starts_with("I decided something"), "{said:?}");
    assert!(said.ends_with(": \x1b[200~I accept: right.\x1b[201~\r\n"));
    assert_eq!(said.matches("I accept").count(), 1);

    // Its agent asks for a permission: it is still at work on it. It ends
    // its turn while no client looks: it is no longer.
    client.report(&here, AgentEvent::new(AgentEventKind::TurnStarted));
    wait_for_answer(&mut client, second, |step| *step == AnswerStep::Taken);
    client.report(&here, AgentEvent::new(AgentEventKind::Blocked));
    client.status(&here, Status::Waiting);
    wait_for_answer(&mut client, second, |step| *step == AnswerStep::Taken);
    client.report(&here, AgentEvent::new(AgentEventKind::TurnEnded));
    drop(client);
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    wait_for_answer(&mut client, second, is_back);

    // Given to an agent that is started with it, it comes back with the end
    // of its session.
    let decision = decisions(&mut client, &[]).decisions.remove(0);
    let given = QuestionRequest::Decide(Box::new(AnswerDecision {
        decision,
        elsewhere: false,
        choice: DecisionChoice::Refuse,
        words: "No.".to_owned(),
        to: here.clone(),
        told: "I refuse.".to_owned(),
        given: true,
    }));
    let ServerReply::Number(third) = client.request(ClientRequest::Questions(given)) else {
        panic!("it has no number");
    };
    wait_for_answer(&mut client, third, |step| *step == AnswerStep::Written);
    client.expect_ok(ClientRequest::CloseSession(here));
    let back = wait_for_answer(&mut client, third, is_back);
    assert_eq!(back, AnswerStep::Back("its agent is gone".to_owned()));
}

#[test]
fn a_repository_with_too_much_in_its_topics_is_read_in_part_and_says_so() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let topics = |top: &Path| top.join(".gypaete/topics");
    // Four of these are what is read of a branch.
    let long = |title: &str| format!("# {title}\n\n{}\n", "x".repeat(60_000));
    let write = |top: &Path, name: &str, text: &str| {
        std::fs::create_dir_all(topics(top)).expect("a directory");
        let path = topics(top).join(format!("{name}.md"));
        std::fs::write(path, text).expect("write a file");
    };
    let commit = |top: &Path| {
        git(top, &["add", "--all"]);
        git(top, &["commit", "--quiet", "--message", "topics"]);
    };
    write(&app, "home", "# home\n");
    commit(&app);
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "z-fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "z-fix");
    for name in ["a", "b", "c", "d", "e", "f", "z-fix"] {
        write(&fix, name, &long(name));
    }
    let mut told = || {
        let request = ClientRequest::ReadOverview {
            repository: "app".to_owned(),
        };
        let ServerReply::Overview(overview) = client.request(request) else {
            panic!("an overview is expected");
        };
        let topics = overview.topics.expect("they are read");
        let files = topics.files.into_iter();
        let files = files.map(|file| format!("{} {}", file.name, file.branch));
        (files.collect::<Vec<_>>(), topics.left_out)
    };
    // Its own comes before the others, as it is on the disk and as it is
    // committed.
    let expected = ["a z-fix", "b z-fix", "c z-fix", "home ", "z-fix z-fix"];
    let expected = expected.map(str::to_owned).to_vec();
    assert_eq!(told(), (expected.clone(), 3));
    commit(&fix);
    git(&fix, &["checkout", "--quiet", "--detach"]);
    assert_eq!(told(), (expected, 3));

    // What is not read of main is not told as if a branch had made it.
    git(&app, &["merge", "--quiet", "z-fix"]);
    for name in 0..20 {
        write(&app, &format!("m{name:02}"), &long("main"));
    }
    commit(&app);
    git(&app, &["branch", "later"]);
    let (files, left_out) = told();
    assert!(files.iter().all(|file| file.ends_with(' ')), "{files:?}");
    assert_eq!(files.len() as u64 + left_out, 28);
    assert!(left_out > 0);
}

#[test]
fn a_worktree_is_ready_to_be_merged_until_something_moves() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    std::fs::create_dir(fix.join("inside")).expect("a directory");
    let ready = |at: &Path, summary: &str| ClientRequest::MarkReady {
        directory: text(at),
        summary: summary.to_owned(),
        session: None,
        answers: Vec::new(),
        card: Card::default(),
    };
    let undo = |at: &Path| ClientRequest::UnmarkReady {
        directory: text(at),
    };
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    let listed = |client: &mut TestClient| client.worktrees("app")[1].readiness.clone();
    let told = |ahead, behind| {
        Some(Readiness {
            summary: "the wheel scrolls".to_owned(),
            ahead,
            behind,
            session: None,
            goes_with_main: false,
            // Nobody else is there to be in the way of.
            in_the_way_of: (ahead > 0 && behind == 0).then(Vec::new),
            review: None,
            card: Card::default(),
            pictures: None,
        })
    };

    // Nothing to merge, then something that is not committed.
    let nothing = client.expect_error(ready(&fix, ""));
    assert_eq!(nothing.code, ErrorCode::Failed);
    assert_eq!(
        nothing.message,
        "fix has no commit that main does not have: there is nothing to merge"
    );
    git(&fix, &commit);
    std::fs::write(fix.join("notes"), "to do").expect("a file");
    let changed = client.expect_error(ready(&fix, ""));
    assert!(
        changed.message.contains("not committed"),
        "{}",
        changed.message
    );
    std::fs::remove_file(fix.join("notes")).expect("removed");
    assert_eq!(listed(&mut client), None);

    // From anywhere inside the worktree.
    watcher.expect_ok(ClientRequest::Subscribe);
    assert_eq!(
        client.request(ready(&fix.join("inside"), "the  wheel\nscrolls")),
        ServerReply::Comparison(Comparison {
            branch: "fix".to_owned(),
            base: "main".to_owned(),
            ahead: 1,
            review: 0,
            unanswered: Vec::new(),
        })
    );
    watcher.event(|event| *event == ServerEvent::WorktreesChanged);
    assert_eq!(listed(&mut client), told(1, 0));
    assert_eq!(client.worktrees("app")[0].readiness, None);

    // Work that goes on is not ready, until it is what it was.
    std::fs::write(fix.join("notes"), "to do").expect("a file");
    assert_eq!(listed(&mut client), None);
    std::fs::remove_file(fix.join("notes")).expect("removed");
    assert_eq!(listed(&mut client), told(1, 0));
    git(&fix, &commit);
    assert_eq!(listed(&mut client), None);
    client.request(ready(&fix, "the wheel scrolls"));
    assert_eq!(listed(&mut client), told(2, 0));
    // Another name for the branch changes nothing of its work.
    client.expect_ok(ClientRequest::RenameBranch {
        repository: "app".to_owned(),
        worktree: "fix".to_owned(),
        branch: "fix/wheel".to_owned(),
    });
    assert_eq!(listed(&mut client), told(2, 0));

    // The main working tree moves on: what it has is to be taken in first.
    // In other words than those of the worktree: a commit made in the same
    // second would be the same one.
    git(
        &app,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "elsewhere",
        ],
    );
    assert_eq!(listed(&mut client), told(2, 1));
    let behind = client.expect_error(ready(&fix, ""));
    assert_eq!(
        behind.message,
        "main has 1 commit that fix/wheel does not have: merge main into fix/wheel, or rebase \
         fix/wheel onto it, run the tests and try again"
    );
    git(&fix, &["merge", "--quiet", "--no-edit", "main"]);
    assert_eq!(listed(&mut client), None);
    client.request(ready(&fix, "the wheel scrolls"));
    assert_eq!(listed(&mut client), told(3, 0));

    // It is taken back, as often as one likes.
    client.expect_ok(undo(&fix));
    client.expect_ok(undo(&fix));
    assert_eq!(listed(&mut client), None);

    // Once merged, with git here, that is what is left to say, whatever the
    // main working tree has besides.
    client.request(ready(&fix, "the wheel scrolls"));
    assert_eq!(listed(&mut client), told(3, 0));
    git(&app, &["merge", "--quiet", "fix/wheel"]);
    assert_eq!(listed(&mut client), told(0, 0));
    git(&app, &commit);
    assert_eq!(listed(&mut client), told(0, 1));
}

#[test]
fn what_its_author_says_of_the_work_is_kept_with_it() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    let ready = |card: Card| ClientRequest::MarkReady {
        directory: text(&fix),
        summary: "the wheel scrolls".to_owned(),
        session: None,
        answers: Vec::new(),
        card,
    };
    let card = |client: &mut TestClient| {
        let readiness = client.worktrees("app")[1].readiness.clone();
        readiness.expect("it is ready").card
    };
    let said = Card {
        for_you: "  The wheel scrolls the page.\n".to_owned(),
        could_go_wrong: "A touchpad scrolls fast.".to_owned(),
        ..Card::default()
    };
    git(&fix, &commit);
    client.request(ready(said.clone()));
    let kept = Card {
        for_you: "The wheel scrolls the page.".to_owned(),
        ..said
    };
    assert_eq!(card(&mut client), kept);

    // Said again without one, after a correction: it still says what the
    // work is.
    git(&fix, &commit);
    client.request(ready(Card::default()));
    assert_eq!(card(&mut client), kept);
    let other = Card {
        not_done: "Touchpads.".to_owned(),
        ..Card::default()
    };
    client.request(ready(other.clone()));
    assert_eq!(card(&mut client), other);
}

#[test]
fn a_worktree_that_is_ready_is_merged_and_removed_with_its_sessions() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let session = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    client.expect_ok(ClientRequest::Subscribe);
    let head = |at: &Path| git(at, &["rev-parse", "HEAD"]);
    let start = head(&app);
    let ready = |client: &mut TestClient| {
        let mark = ClientRequest::MarkReady {
            directory: text(&fix),
            summary: String::new(),
            session: Some(session.id.clone()),
            answers: Vec::new(),
            card: Card::default(),
        };
        let reply = client.request(mark);
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
        let readiness = client.worktrees("app")[1].readiness.clone();
        assert_eq!(
            readiness.expect("it is ready").session,
            Some(session.id.clone())
        );
    };
    let merge = |head: &str, close: &[&SessionId]| ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        head: head.to_owned(),
        close: close.iter().map(|id| (*id).clone()).collect(),
        delete_branch: false,
    };
    // Whatever it is refused for, nothing is merged and nothing is lost.
    let refused = |client: &mut TestClient, request: ClientRequest, words: &str| {
        let refusal = client.expect_error(request).message;
        assert!(refusal.contains(words), "{refusal}");
        assert_eq!(head(&app), start);
        assert!(fix.exists());
        assert_eq!(client.list().len(), 1);
    };

    std::fs::write(fix.join("wheel"), "scrolls\n").expect("write a file");
    git(&fix, &["add", "wheel"]);
    git(&fix, &["commit", "--quiet", "--message", "work"]);
    let work = head(&fix);
    // Not said to be ready.
    refused(&mut client, merge(&work, &[&session.id]), "not ready");
    ready(&mut client);
    // Another commit than the one the user agreed to.
    refused(&mut client, merge(&start, &[&session.id]), "not ready");
    // A session the user was not told of.
    refused(&mut client, merge(&work, &[]), "still runs in fix");
    // An agent at work.
    client.report(&session.id, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&session.id, Status::Working);
    refused(&mut client, merge(&work, &[&session.id]), "at work");
    client.report(&session.id, AgentEvent::new(AgentEventKind::TurnEnded));
    client.status(&session.id, Status::Done);
    // Something that is not committed, there or in the way.
    std::fs::write(fix.join("notes"), "to do\n").expect("write a file");
    refused(&mut client, merge(&work, &[&session.id]), "not committed");
    std::fs::remove_file(fix.join("notes")).expect("delete it");
    std::fs::write(app.join("wheel"), "mine\n").expect("write a file");
    let in_the_way = || merge(&work, &[&session.id]);
    refused(&mut client, in_the_way(), "Nothing was merged");
    // Nor is it replaced when git ignores it.
    std::fs::write(app.join(".git/info/exclude"), "wheel\n").expect("write a file");
    refused(&mut client, in_the_way(), "holds wheel");
    let mine = std::fs::read_to_string(app.join("wheel")).expect("read it");
    assert_eq!(mine, "mine\n");
    std::fs::remove_file(app.join("wheel")).expect("delete it");
    // A main working tree on no branch, or that moved on.
    git(&app, &["checkout", "--quiet", "--detach"]);
    refused(&mut client, merge(&work, &[&session.id]), "on no branch");
    git(&app, &["checkout", "--quiet", "main"]);
    git(&fix, &["worktree", "lock", &text(&fix)]);
    refused(&mut client, merge(&work, &[&session.id]), "locked");
    git(&fix, &["worktree", "unlock", &text(&fix)]);

    client.expect_ok(merge(&work, &[&session.id]));
    assert_eq!(head(&app), work);
    assert_eq!(git(&app, &["branch", "--show-current"]), "main");
    assert!(app.join("wheel").exists() && !fix.exists());
    assert_eq!(client.list(), []);
    assert_eq!(client.worktrees("app").len(), 1);
    // Its branch stays.
    assert_eq!(git(&app, &["rev-parse", "fix"]), work);
}

/// Waits until this is said of the update of a worktree of `app`, as a
/// client that subscribed sees it.
fn wait_for_update(client: &mut TestClient, name: &str, step: Option<&UpdateStep>) {
    loop {
        let worktrees = client.worktrees("app");
        let worktree = worktrees.iter().find(|worktree| worktree.name == name);
        let update = worktree.and_then(|worktree| worktree.update.as_ref());
        if update.map(|update| &update.step) == step {
            return;
        }
        client.event(|event| *event == ServerEvent::WorktreesChanged);
    }
}

#[test]
fn the_agents_of_those_a_merge_makes_late_are_asked_one_at_a_time() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let at_rest = |client: &mut TestClient, session: &SessionId, kind, status| {
        client.report(session, AgentEvent::new(kind));
        client.status(session, status);
    };
    let ready = |client: &mut TestClient, name: &str, session: &SessionId| {
        let mark = ClientRequest::MarkReady {
            directory: text(&directory.worktree("app", name)),
            summary: String::new(),
            session: Some(session.clone()),
            answers: Vec::new(),
            card: Card::default(),
        };
        let reply = client.request(mark);
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    };
    let merge = |client: &mut TestClient, name: &str, session: &SessionId| {
        let head = git(&directory.worktree("app", name), &["rev-parse", "HEAD"]);
        client.expect_ok(ClientRequest::MergeWorktree {
            repository: "app".to_owned(),
            name: name.to_owned(),
            head,
            close: vec![session.clone()],
            delete_branch: false,
        });
    };
    let asked = |name: &str| {
        let file = directory.data_dir().join("worktrees/app");
        std::fs::read_to_string(file.join(format!("{name}.asked"))).unwrap_or_default()
    };
    let asked_once = |name: &str| {
        let deadline = Instant::now() + PATIENCE;
        while asked(name).is_empty() {
            assert!(Instant::now() < deadline, "{name} was not asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = asked(name);
        let start = format!(
            "\x1b[200~Gypaete: main has moved on since you said that this worktree is ready to \
             be merged. Merge main into {name}, resolve the conflicts"
        );
        assert!(said.starts_with(&start), "{said:?}");
        assert!(said.ends_with("the user does.\x1b[201~\r\n"), "{said:?}");
        assert_eq!(said.matches('\r').count(), 1, "{said:?}");
    };

    let mut sessions = Vec::new();
    for name in ["a", "b", "c"] {
        let session = client
            .try_create(CreateSession {
                program: claude.clone(),
                // That of whoever runs the tests can be one of another project.
                env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                cwd: "/".to_owned(),
                size: GridSize::new(80, 8),
                worktree: Some(branch("app", name)),
                ..CreateSession::default()
            })
            .expect("the agent starts");
        let path = directory.worktree("app", name);
        std::fs::write(path.join(name), "work\n").expect("write a file");
        git(&path, &["add", name]);
        git(&path, &["commit", "--quiet", "--message", name]);
        at_rest(
            &mut client,
            &session.id,
            AgentEventKind::Started,
            Status::Idle,
        );
        ready(&mut client, name, &session.id);
        sessions.push(session.id);
    }
    let [a, b, c] = &sessions[..] else {
        unreachable!("three of them");
    };

    // What the user is typing is not sent with the message.
    client.type_text(b, "half a tho");
    client.screen(b, |screen| screen.text().contains("half a tho"));
    merge(&mut client, "a", a);
    let typed = UpdateStep::Held("something is typed or open in its terminal".to_owned());
    wait_for_update(&mut client, "b", Some(&typed));
    wait_for_update(&mut client, "c", Some(&UpdateStep::After("b".to_owned())));
    assert_eq!(asked("b"), "");
    client.type_text(b, "\x7f");
    wait_for_update(&mut client, "b", Some(&UpdateStep::Asked));
    asked_once("b");

    // Its agent does what it was asked, and the next one waits for the merge.
    at_rest(&mut client, b, AgentEventKind::TurnStarted, Status::Working);
    git(
        &directory.worktree("app", "b"),
        &["merge", "--quiet", "--no-edit", "main"],
    );
    ready(&mut client, "b", b);
    at_rest(&mut client, b, AgentEventKind::TurnEnded, Status::Done);
    wait_for_update(&mut client, "b", None);
    wait_for_update(&mut client, "c", Some(&UpdateStep::After("b".to_owned())));
    assert_eq!(asked("c"), "");

    // An agent that waits for an answer is not given this one.
    at_rest(&mut client, c, AgentEventKind::Blocked, Status::Waiting);
    merge(&mut client, "b", b);
    let waits = UpdateStep::Held("its agent waits for you".to_owned());
    wait_for_update(&mut client, "c", Some(&waits));
    assert_eq!(asked("c"), "");
    at_rest(&mut client, c, AgentEventKind::TurnEnded, Status::Done);
    wait_for_update(&mut client, "c", Some(&UpdateStep::Asked));
    asked_once("c");

    // It ends its turn without being ready, and the user leaves it there.
    at_rest(&mut client, c, AgentEventKind::TurnStarted, Status::Working);
    at_rest(&mut client, c, AgentEventKind::TurnEnded, Status::Done);
    let stopped = "its agent stopped without saying that it is ready";
    let stopped = UpdateStep::Blocked(stopped.to_owned());
    wait_for_update(&mut client, "c", Some(&stopped));
    client.expect_ok(ClientRequest::LeaveWorktree {
        repository: "app".to_owned(),
        name: String::new(),
    });
    wait_for_update(&mut client, "c", None);
    asked_once("c");
    let refusal = client.expect_error(ClientRequest::UpdateWorktree {
        repository: "app".to_owned(),
        name: "nothing".to_owned(),
    });
    assert_eq!(refusal.code, ErrorCode::NotFound);
}

#[test]
fn a_worktree_is_not_merged_once_the_main_working_tree_moved_on() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let session = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let commit = |at: &Path, words: &str| {
        let args = ["commit", "--quiet", "--allow-empty", "--message", words];
        git(at, &args);
        git(at, &["rev-parse", "HEAD"])
    };
    let work = commit(&fix, "work");
    let mark = ClientRequest::MarkReady {
        directory: text(&fix),
        summary: String::new(),
        session: None,
        answers: Vec::new(),
        card: Card::default(),
    };
    assert!(matches!(client.request(mark), ServerReply::Comparison(_)));
    let elsewhere = commit(&app, "elsewhere");
    let refusal = client.expect_error(ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        head: work,
        close: vec![session.id],
        delete_branch: true,
    });
    assert!(refusal.message.contains("not ready"), "{refusal:?}");
    assert_eq!(git(&app, &["rev-parse", "HEAD"]), elsewhere);
    assert!(fix.exists());
    assert_eq!(
        git(
            &app,
            &["branch", "--list", "--format=%(refname:short)", "fix"]
        ),
        "fix"
    );
}

#[test]
fn a_worktree_goes_with_its_branch_and_what_is_kept_for_it_elsewhere() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    // What the script of the repository is told, in the order it is run.
    let cleared = directory.0.path().join("cleared");
    let script = format!(
        "#!/bin/sh\n[ ! -e \"$GYPAETE_WORKTREE\" ] || exit 1\n\
         echo \"$PWD $GYPAETE_REPOSITORY $GYPAETE_WORKTREE\" >>'{}'\n",
        cleared.display()
    );
    let teardown = app.join(".gypaete/teardown");
    write_program(&teardown, &script);
    let cleared_for = |worktrees: &[&Path]| {
        let expected: String = worktrees
            .iter()
            .map(|path| format!("{0} {0} {1}\n", app.display(), path.display()))
            .collect();
        let deadline = Instant::now() + PATIENCE;
        // Nobody is told when it is done: it is not waited for.
        while std::fs::read_to_string(&cleared).unwrap_or_default() != expected {
            assert!(Instant::now() < deadline, "the script was not run");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let branches = || git(&app, &["branch", "--list", "--format=%(refname:short)"]);
    let worktree = |client: &mut TestClient, name: &str| {
        let session = client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
        let path = directory.worktree("app", name);
        let commit = ["commit", "--quiet", "--allow-empty", "--message", name];
        git(&path, &commit);
        (session.id, path)
    };

    let (session, merged) = worktree(&mut client, "merged");
    let mark = ClientRequest::MarkReady {
        directory: text(&merged),
        summary: String::new(),
        session: None,
        answers: Vec::new(),
        card: Card::default(),
    };
    assert!(matches!(client.request(mark), ServerReply::Comparison(_)));
    client.expect_ok(ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "merged".to_owned(),
        head: git(&merged, &["rev-parse", "HEAD"]),
        close: vec![session],
        delete_branch: true,
    });
    assert_eq!(branches(), "main");
    cleared_for(&[&merged]);

    // A branch that is not merged stays, and that is said. The worktree is
    // gone all the same.
    let (session, ahead) = worktree(&mut client, "ahead");
    let refusal = client.expect_error(ClientRequest::RemoveWorktree {
        repository: "app".to_owned(),
        name: "ahead".to_owned(),
        force: false,
        close: vec![session],
        delete_branch: true,
        finished_at: String::new(),
    });
    let words = "the rest is done, but the branch ahead stays";
    assert!(refusal.message.starts_with(words), "{refusal:?}");
    assert!(!ahead.exists());
    assert_eq!(branches(), "ahead\nmain");
    cleared_for(&[&merged, &ahead]);
}

#[test]
fn only_a_worktree_on_a_branch_is_said_to_be_ready() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    let ready = |at: &str| ClientRequest::MarkReady {
        directory: at.to_owned(),
        summary: String::new(),
        session: None,
        answers: Vec::new(),
        card: Card::default(),
    };
    // A repository the daemon was not told of.
    assert_eq!(
        client.expect_error(ready(&text(&app))).code,
        ErrorCode::NotFound
    );
    client.add_repository(&app, "").expect("added");
    let main = client.expect_error(ready(&text(&app)));
    assert_eq!(main.code, ErrorCode::Invalid);
    assert!(
        main.message.contains("is the main working tree of app"),
        "{}",
        main.message
    );
    assert_eq!(client.expect_error(ready("fix")).code, ErrorCode::Invalid);
    assert_eq!(
        client.expect_error(ready(&text(directory.0.path()))).code,
        ErrorCode::Invalid
    );

    let session = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    git(&fix, &commit);
    git(&fix, &["checkout", "--quiet", "--detach"]);
    let detached = client.expect_error(ready(&text(&fix)));
    assert!(
        detached.message.contains("fix is on no branch"),
        "{}",
        detached.message
    );

    // What was said goes with the worktree: one made again for the same
    // branch, on the same commit, was not said to be ready.
    git(&fix, &["checkout", "--quiet", "fix"]);
    client.request(ready(&text(&fix)));
    assert!(client.worktrees("app")[1].readiness.is_some());
    client.expect_ok(ClientRequest::RemoveWorktree {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        force: false,
        close: vec![session.id],
        delete_branch: false,
        finished_at: String::new(),
    });
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    assert_eq!(client.worktrees("app")[1].readiness, None);
}

#[test]
fn the_end_of_a_turn_in_a_repository_has_the_worktrees_listed_again() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let inside = client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let report = |session: &SessionId, kind| ClientRequest::AgentEvent {
        session: session.clone(),
        event: AgentEvent::new(kind),
        takes_note: false,
    };
    watcher.expect_ok(ClientRequest::Subscribe);
    client.expect_ok(report(&inside.id, AgentEventKind::TurnStarted));
    watcher.event(|event| matches!(event, ServerEvent::SessionChanged(_)));
    assert!(
        !watcher.events.contains(&ServerEvent::WorktreesChanged),
        "nothing was done yet"
    );
    client.expect_ok(report(&inside.id, AgentEventKind::TurnEnded));
    watcher.event(|event| *event == ServerEvent::WorktreesChanged);
}

#[test]
fn a_name_is_proposed_for_a_new_worktree() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let propose = |repository: &str| ClientRequest::ProposeWorktree {
        repository: repository.to_owned(),
    };
    let ServerReply::ProposedName(name) = client.request(propose("app")) else {
        panic!("a name is proposed");
    };
    assert!(!name.is_empty());
    // Nothing was made.
    assert_eq!(client.worktrees("app").len(), 1);
    assert_eq!(git(&app, &["branch", "--list", &name]), "");
    // It can be used as it is.
    let session = client
        .create_in_worktree(branch("app", &name), "exec cat")
        .expect("the session starts");
    assert_eq!(session.worktree, name);
    assert_eq!(
        client.expect_error(propose("nothing")).code,
        ErrorCode::NotFound
    );
}

#[test]
fn the_changes_of_a_worktree_are_read_file_by_file() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    client
        .create_in_worktree(branch("app", "fix"), "exec cat")
        .expect("the session starts");
    let fix = directory.worktree("app", "fix");
    let list = |client: &mut TestClient, name: &str| {
        let request = ClientRequest::ListChanges {
            repository: "app".to_owned(),
            name: name.to_owned(),
        };
        match client.request(request) {
            ServerReply::Changes(changes) => changes,
            other => panic!("expected changes, got {other:?}"),
        }
    };
    let nothing = list(&mut client, "fix");
    assert_eq!(nothing.files, []);
    assert_eq!((nothing.commits, &nothing.base), (0, &nothing.head));

    let long: String = (0..5000).map(|number| format!("line {number}\n")).collect();
    std::fs::write(fix.join("long"), &long).expect("write a file");
    git(&fix, &["add", "long"]);
    git(&fix, &["commit", "--quiet", "--message", "a long file"]);
    std::fs::write(fix.join("long"), format!("first\n{long}")).expect("write a file");
    std::fs::write(fix.join("new"), "not told\n").expect("write a file");
    // The main working tree goes on, and holds what is not committed.
    git(
        &app,
        &["commit", "--quiet", "--allow-empty", "--message", "on"],
    );
    std::fs::write(app.join("mine"), "mine\n").expect("write a file");

    let changes = list(&mut client, "fix");
    assert_eq!(changes.branch, "fix");
    assert_eq!(changes.base_branch, "main");
    assert_eq!(changes.base, nothing.head);
    assert_eq!(changes.commits, 1);
    let told: Vec<_> = changes
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.uncommitted, file.extent))
        .collect();
    let added = |added| FileExtent::Lines { added, removed: 0 };
    assert_eq!(
        told,
        [
            ("long", false, added(5000)),
            ("long", true, added(1)),
            ("new", true, added(1)),
        ]
    );

    // What it touches is named by the top folders, of what was committed
    // only, until the repository names its areas (ADR 0059).
    assert_eq!(changes.touches, ["long"]);
    assert!(!changes.areas_named && !changes.checked);
    std::fs::create_dir_all(app.join(".gypaete")).expect("a directory");
    std::fs::write(
        app.join(".gypaete/areas"),
        "long the long file\nnew the new one\n",
    )
    .expect("write a file");
    let named = list(&mut client, "fix");
    assert_eq!(
        (named.touches, named.untouched, named.areas_named),
        (
            vec!["the long file".to_owned()],
            vec!["the new one".to_owned()],
            true
        )
    );
    std::fs::remove_dir_all(app.join(".gypaete")).expect("removed");
    // A long file comes in several parts, and all of it comes.
    let read = |file: &ChangedFile, skip: usize| ReadChange {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        base: changes.base.clone(),
        head: changes.head.clone(),
        file: file.clone(),
        skip: skip as u64,
    };
    let mut lines = Vec::new();
    let mut parts = 0;
    loop {
        let request = ClientRequest::ReadChange(read(&changes.files[0], lines.len()));
        let ServerReply::ChangedLines(part) = client.request(request) else {
            panic!("expected lines");
        };
        parts += 1;
        lines.extend(part.lines);
        if !part.more {
            break;
        }
    }
    assert_eq!(parts, 3);
    assert_eq!(lines.len(), 5001);
    assert_eq!(lines[0].kind, LineChange::Hunk);
    assert_eq!(
        (lines[5000].new, lines[5000].text.as_str()),
        (5000, "line 4999")
    );
    let request = ClientRequest::ReadChange(read(&changes.files[2], 0));
    let ServerReply::ChangedLines(new) = client.request(request) else {
        panic!("expected lines");
    };
    assert_eq!(new.lines.len(), 1);
    assert_eq!(new.lines[0].text, "not told");

    // The main working tree only has what is not committed.
    let main = list(&mut client, "");
    assert_eq!((main.commits, main.files.len()), (0, 1));
    assert_eq!(main.files[0].path, "mine");
    assert!(main.files[0].untracked);

    // Nothing is read outside the worktree, nor from what is no commit.
    let mut outside = read(&changes.files[2], 0);
    outside.file.path = "../../secret".to_owned();
    let error = client.expect_error(ClientRequest::ReadChange(outside));
    assert_eq!(error.code, ErrorCode::Invalid);
    let mut option = read(&changes.files[0], 0);
    option.base = "--output=here".to_owned();
    let error = client.expect_error(ClientRequest::ReadChange(option));
    assert_eq!(error.code, ErrorCode::Invalid);
}

#[test]
fn what_is_not_committed_is_committed_once_its_agent_is_at_rest() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Test"]);
    git(&app, &["config", "user.email", "test@example.invalid"]);
    client.add_repository(&app, "").expect("added");
    let agent = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        "#!/bin/sh\nexec cat\n",
    ));
    let session = client
        .try_create(CreateSession {
            program: agent,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(200, 6),
            worktree: Some(branch("app", "fix")),
            ..CreateSession::default()
        })
        .expect("the agent starts")
        .id;
    client.expect_ok(ClientRequest::Subscribe);
    let fix = directory.worktree("app", "fix");
    std::fs::write(fix.join("README"), "two\n").expect("write a file");
    std::fs::write(fix.join("new"), "new\n").expect("write a file");
    std::fs::write(fix.join("unseen"), "unseen\n").expect("write a file");
    let head = git(&fix, &["rev-parse", "HEAD"]);
    let commit = |message: &str, head: &str| {
        ClientRequest::CommitChanges(CommitChanges {
            repository: "app".to_owned(),
            name: "fix".to_owned(),
            head: head.to_owned(),
            paths: vec!["README".to_owned(), "new".to_owned()],
            message: message.to_owned(),
        })
    };
    let refused = |client: &mut TestClient, why: &str| {
        let error = client.expect_error(commit("what was left", &head));
        assert_eq!(error.code, ErrorCode::Failed);
        assert!(error.message.contains(why), "{}", error.message);
    };

    // Not while its agent is at work, waits, or has said nothing yet.
    refused(&mut client, "has said nothing yet");
    client.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&session, Status::Working);
    refused(&mut client, "while an agent is at work there");
    client.report(&session, AgentEvent::new(AgentEventKind::Blocked));
    client.status(&session, Status::Waiting);
    refused(&mut client, "waits for an answer");
    client.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    client.status(&session, Status::Done);

    // Not without words, nor out of the worktree, nor from another commit.
    let error = client.expect_error(commit("  \n", &head));
    assert_eq!(error.code, ErrorCode::Invalid);
    let mut outside = commit("x", &head);
    if let ClientRequest::CommitChanges(outside) = &mut outside {
        outside.paths.push("../secret".to_owned());
    }
    assert_eq!(client.expect_error(outside).code, ErrorCode::Invalid);
    let error = client.expect_error(commit("x", "0123abcd"));
    assert!(
        error.message.contains("list them again"),
        "{}",
        error.message
    );

    // What was listed is committed, and nothing else.
    client.expect_ok(commit("what was left", &head));
    client.event(|event| *event == ServerEvent::WorktreesChanged);
    assert_eq!(git(&fix, &["log", "-1", "--format=%s"]), "what was left");
    assert_eq!(
        git(&fix, &["show", "--name-only", "--format=", "HEAD"]),
        "README\nnew"
    );
    assert_eq!(git(&fix, &["status", "--porcelain"]), "?? unseen");

    // The main working tree too, where no agent is.
    std::fs::write(app.join("mine"), "mine\n").expect("write a file");
    let main_head = git(&app, &["rev-parse", "HEAD"]);
    client.expect_ok(ClientRequest::CommitChanges(CommitChanges {
        repository: "app".to_owned(),
        name: String::new(),
        head: main_head,
        paths: vec!["mine".to_owned()],
        message: "mine".to_owned(),
    }));
    assert_eq!(git(&app, &["status", "--porcelain"]), "");
}

#[test]
fn a_branch_is_told_from_its_remote_pushed_and_pulled() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let app = directory.repository("app");
    let mut client = directory.client();
    client.add_repository(&app, "").expect("it is added");
    client.expect_ok(ClientRequest::Subscribe);
    let news = |event: &ServerEvent| *event == ServerEvent::WorktreesChanged;
    let remote = |client: &mut TestClient| client.worktrees("app")[0].remote.clone();
    let branch = |exists: bool, ahead: u64, behind: u64| {
        Some(RemoteBranch {
            remote: "origin".to_owned(),
            exists,
            ahead,
            behind,
            trouble: String::new(),
        })
    };
    let push_up_to = |commit: &str| ClientRequest::PushBranch {
        repository: "app".to_owned(),
        name: String::new(),
        commit: commit.to_owned(),
    };
    let push = || push_up_to("");
    let pull = || ClientRequest::PullBranch {
        repository: "app".to_owned(),
        name: String::new(),
    };
    let fetch = |unless_within_seconds: u64| ClientRequest::FetchRemotes {
        repository: String::new(),
        unless_within_seconds,
    };

    assert_eq!(remote(&mut client), None);
    let refused = client.expect_error(push());
    assert!(refused.message.contains("which remote"), "{refused:?}");

    let hub = directory.0.path().join("hub.git");
    let hub_path = hub.to_str().expect("a readable path");
    git(&app, &["init", "--quiet", "--bare", hub_path]);
    git(&app, &["remote", "add", "origin", hub_path]);
    assert_eq!(remote(&mut client), branch(false, 0, 0));
    client.expect_ok(push());
    client.event(news);
    assert_eq!(remote(&mut client), branch(true, 0, 0));
    git(&app, &["commit", "--quiet", "--allow-empty", "-m", "a"]);
    assert_eq!(remote(&mut client), branch(true, 1, 0));
    client.expect_ok(push());
    client.event(news);

    // Somebody else pushes: it is known once the remote was asked, which is
    // not done again too soon unless the user asks.
    client.expect_ok(fetch(3600));
    let elsewhere = directory.0.path().join("elsewhere");
    let there = elsewhere.to_str().expect("a readable path");
    git(&app, &["clone", "--quiet", "-b", "main", hub_path, there]);
    git(
        &elsewhere,
        &["commit", "--quiet", "--allow-empty", "-m", "b"],
    );
    git(&elsewhere, &["push", "--quiet"]);
    client.expect_ok(fetch(3600));
    assert_eq!(remote(&mut client), branch(true, 0, 0));
    assert!(!client.events.iter().any(news));
    client.expect_ok(fetch(0));
    client.event(news);
    assert_eq!(remote(&mut client), branch(true, 0, 1));
    client.expect_ok(pull());
    client.event(news);
    assert_eq!(remote(&mut client), branch(true, 0, 0));
    assert_eq!(
        git(&app, &["rev-parse", "HEAD"]),
        git(&elsewhere, &["rev-parse", "HEAD"])
    );

    // Somebody else committed a file that git ignores here.
    std::fs::write(app.join(".git/info/exclude"), ".env\n").expect("write a file");
    std::fs::write(app.join(".env"), "mine\n").expect("write a file");
    std::fs::write(elsewhere.join(".env"), "theirs\n").expect("write a file");
    git(&elsewhere, &["add", ".env"]);
    git(&elsewhere, &["commit", "--quiet", "-m", "settings"]);
    git(&elsewhere, &["push", "--quiet"]);
    client.expect_ok(fetch(0));
    client.event(news);
    let refused = client.expect_error(pull());
    assert!(refused.message.contains("holds .env"), "{refused:?}");
    let mine = std::fs::read_to_string(app.join(".env")).expect("read it");
    assert_eq!(mine, "mine\n");
    std::fs::remove_file(app.join(".env")).expect("delete it");
    client.expect_ok(pull());
    client.event(news);

    // Each has what the other has not: neither is done.
    git(
        &elsewhere,
        &["commit", "--quiet", "--allow-empty", "-m", "c"],
    );
    git(&elsewhere, &["push", "--quiet"]);
    git(&app, &["commit", "--quiet", "--allow-empty", "-m", "d"]);
    client.expect_ok(fetch(0));
    client.event(news);
    assert_eq!(remote(&mut client), branch(true, 1, 1));
    client.expect_error(push());
    client.expect_error(pull());

    // A remote that cannot be asked: the user who asked is told, and it is
    // said of the branch either way.
    std::fs::remove_dir_all(&hub).expect("the remote goes away");
    client.expect_error(fetch(0));
    client.event(news);
    let trouble = |client: &mut TestClient| remote(client).expect("a remote").trouble;
    assert!(!trouble(&mut client).is_empty());
    std::thread::sleep(Duration::from_millis(1100));
    client.expect_ok(fetch(1));
    assert!(!trouble(&mut client).is_empty());
    directory.stop_everything(daemon);
}

/// Waits until this is how far what was handed over is, as a client that
/// subscribed is told of a session.
fn wait_for_handover(client: &mut TestClient, session: &SessionId, step: &HandoverStep) -> u64 {
    let is_there =
        |info: &SessionInfo| info.handovers.iter().find(|one| one.step == *step).cloned();
    let event = client.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info)
            if info.id == *session && is_there(info).is_some())
    });
    let ServerEvent::SessionChanged(info) = event else {
        unreachable!("only those are waited for");
    };
    is_there(&info).expect("it is there").id
}

#[test]
fn a_request_goes_to_the_agent_that_is_on_its_subject() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let start = |client: &mut TestClient, name: &str, proposal: u64| {
        client.try_create(CreateSession {
            program: claude.clone(),
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", name)),
            proposal,
            ..CreateSession::default()
        })
    };
    let here = start(&mut client, "here", 0).expect("the agent starts").id;
    let there = start(&mut client, "there", 0).expect("the agent starts").id;
    client.report(&there, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&there, Status::Working);
    let hand_over = |to: &SessionId, summary: &str| ClientRequest::HandOver {
        from: here.clone(),
        to: to.clone(),
        summary: summary.to_owned(),
        message: "Slowly.\n/clear".to_owned(),
        at_once: false,
    };
    let asked = || {
        let file = directory.data_dir().join("worktrees/app/there.asked");
        std::fs::read_to_string(file).unwrap_or_default()
    };

    // It waits for the agent, and both sides are told.
    client.expect_ok(hand_over(&there, "Turn the bones"));
    let held = HandoverStep::Held("its agent is at work".to_owned());
    let first = wait_for_handover(&mut client, &here, &held);
    assert_eq!(wait_for_handover(&mut client, &there, &held), first);
    // One that is taken back is not written.
    client.expect_ok(hand_over(&there, "Count the bones"));
    let sessions = client.list();
    let info = sessions.iter().find(|info| info.id == here);
    let handovers = &info.expect("it is there").handovers;
    let [_, second] = &handovers[..] else {
        panic!("two are handed over: {handovers:?}");
    };
    client.expect_ok(ClientRequest::EndHandover {
        id: second.id,
        withdraw: true,
    });
    assert_eq!(asked(), "");
    client.report(&there, AgentEvent::new(AgentEventKind::TurnEnded));
    assert_eq!(
        wait_for_handover(&mut client, &here, &HandoverStep::Given),
        first
    );
    let deadline = Instant::now() + PATIENCE;
    while !asked().ends_with("\r\n") {
        assert!(Instant::now() < deadline, "it was not asked: {:?}", asked());
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = asked();
    assert!(
        said.starts_with("The user asked for this in the worktree here, "),
        "{said:?}"
    );
    assert!(
        said.ends_with(": \x1b[200~Turn the bones\n\nSlowly.\n/clear\x1b[201~\r\n"),
        "{said:?}"
    );
    assert!(!said.contains("Count"), "{said:?}");
    let withdraw = |withdraw| ClientRequest::EndHandover {
        id: first,
        withdraw,
    };
    assert_eq!(client.expect_error(withdraw(true)).code, ErrorCode::Failed);
    client.expect_ok(withdraw(false));

    // The one it is for is closed first.
    client.report(&there, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&there, Status::Working);
    client.expect_ok(hand_over(&there, "Paint the bones"));
    // An agent is there: it is the one to ask.
    let propose = |worktree: &str| ClientRequest::Propose {
        session: here.clone(),
        proposal: Proposal {
            summary: "Turn the bones".to_owned(),
            message: "Slowly.".to_owned(),
            worktree: worktree.to_owned(),
            ..Proposal::default()
        },
    };
    let refusal = client.expect_error(propose("there"));
    let to = format!("--to {there}");
    assert!(refusal.message.ends_with(&to), "{}", refusal.message);
    client.expect_ok(ClientRequest::CloseSession(there.clone()));
    let lost = HandoverStep::Lost("its session was closed first".to_owned());
    wait_for_handover(&mut client, &here, &lost);

    // Nobody is there any more: the user is asked to start one.
    let refusal = client.expect_error(propose("nowhere"));
    assert_eq!(refusal.code, ErrorCode::NotFound);
    client.expect_ok(propose("there"));
    let sessions = client.list();
    let info = sessions.iter().find(|info| info.id == here);
    let proposals = &info.expect("it is there").proposals;
    let [proposal] = &proposals[..] else {
        panic!("one is proposed: {proposals:?}");
    };
    assert_eq!(proposal.worktree, "there");
    let started = start(&mut client, "", proposal.id).expect("it starts");
    assert_eq!(started.worktree, "there");
    assert_eq!(started.cwd, text(&directory.worktree("app", "there")));
    assert_eq!(started.args, ["--", "Slowly."]);
    assert_eq!(client.worktrees("app").len(), 3);
}

/// A repository `app` whose worktrees are ready to be merged at once, each
/// with one file of its own name.
struct Group {
    directory: TestDir,
    daemon: Option<Daemon>,
    client: TestClient,
    app: PathBuf,
}

impl Group {
    /// `check` is the script that runs the tests: its commands run in the
    /// folder where the worktrees are put together, and `$OUT` is a directory
    /// that is in no working tree.
    fn new(names: &[&str], check: &str) -> Self {
        let directory = TestDir::new();
        let app = directory.repository("app");
        git(&app, &["config", "user.name", "Someone"]);
        git(&app, &["config", "user.email", "someone@example.invalid"]);
        let out = directory.0.path().join("out");
        std::fs::create_dir_all(&out).expect("create a directory");
        let script = format!("#!/bin/sh\nOUT={}\n{check}\n", out.display());
        write_program(&app.join(".gypaete/check"), &script);
        git(&app, &["add", "."]);
        git(&app, &["commit", "--quiet", "--message", "check"]);
        let daemon = directory.start();
        let mut client = directory.client();
        client.add_repository(&app, "").expect("added");
        client.expect_ok(ClientRequest::Subscribe);
        let mut group = Self {
            directory,
            daemon: Some(daemon),
            client,
            app,
        };
        for name in names {
            group.make(name, name, "work\n");
        }
        group
    }

    /// Makes the worktree `name` with a commit that writes a file, and says
    /// that it is ready. It has no session.
    fn make(&mut self, name: &str, file: &str, text: &str) {
        self.make_files(name, &[file], text);
    }

    /// The same, with several files.
    fn make_files(&mut self, name: &str, files: &[&str], text: &str) {
        let session = self
            .client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
        let path = self.directory.worktree("app", name);
        for file in files {
            std::fs::write(path.join(file), text).expect("write a file");
            git(&path, &["add", file]);
        }
        git(&path, &["commit", "--quiet", "--message", name]);
        self.ready(&path).expect("it is ready");
        self.client
            .expect_ok(ClientRequest::CloseSession(session.id));
    }

    fn ready(&mut self, directory: &Path) -> Result<gypaete_proto::Comparison, ErrorReply> {
        let mark = ClientRequest::MarkReady {
            directory: text(directory),
            summary: "it works".to_owned(),
            session: None,
            answers: Vec::new(),
            card: Card::default(),
        };
        match self.client.request(mark) {
            ServerReply::Comparison(comparison) => Ok(comparison),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected a comparison, got {other:?}"),
        }
    }

    fn head(&self, name: &str) -> String {
        let path = match name {
            "" => self.app.clone(),
            FOLDER => self.folder(),
            name => self.directory.worktree("app", name),
        };
        git(&path, &["rev-parse", "HEAD"])
    }

    fn folder(&self) -> PathBuf {
        let data = self.directory.data_dir();
        let data = data.canonicalize().expect("a data directory");
        data.join("together/app").join(FOLDER)
    }

    fn candidates(&self, names: &[&str]) -> Vec<Candidate> {
        let one = |name: &&str| Candidate {
            name: (*name).to_owned(),
            head: self.head(name),
        };
        names.iter().map(one).collect()
    }

    fn asked(request: TogetherRequest) -> ClientRequest {
        ClientRequest::Together {
            repository: "app".to_owned(),
            request,
        }
    }

    fn merge(&self, names: &[&str]) -> ClientRequest {
        Self::asked(TogetherRequest::Merge(MergeTogether {
            worktrees: self.candidates(names),
            delete_branches: true,
            start: start(),
            ..MergeTogether::default()
        }))
    }

    /// What is said of the merge that is under way, if one is.
    fn told(&mut self) -> Option<Together> {
        let worktrees = self.client.worktrees("app");
        worktrees.into_iter().find_map(|worktree| worktree.together)
    }

    fn wait_for(&mut self, step: &TogetherStep) -> Together {
        loop {
            let told = self.told();
            if let Some(told) = told.clone().filter(|told| told.step == *step) {
                return told;
            }
            // The next one that was not looked at yet.
            self.client
                .event(|event| *event == ServerEvent::WorktreesChanged);
        }
    }

    fn wait_for_the_merge(&mut self) -> MergedTogether {
        let is_it = |event: &ServerEvent| matches!(event, ServerEvent::MergedTogether(_));
        match self.client.event(is_it) {
            ServerEvent::MergedTogether(merged) => merged,
            other => unreachable!("{other:?}"),
        }
    }

    /// Lets the script go on that waits for this file.
    fn let_go(&self, file: &str) {
        std::fs::write(self.directory.0.path().join("out").join(file), "").expect("write a file");
    }

    fn names(&mut self) -> Vec<String> {
        let worktrees = self.client.worktrees("app");
        worktrees
            .into_iter()
            .map(|worktree| worktree.name)
            .collect()
    }
}

const FOLDER: &str = "merging..together";

/// Waits until the test says so.
const WAITS: &str = r#"while [ ! -e "$OUT/go" ]; do sleep 0.01; done"#;

fn start() -> StartSession {
    StartSession {
        env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
        size: GridSize::new(80, 8),
        ..StartSession::default()
    }
}

#[test]
fn worktrees_that_go_together_are_tested_as_one_and_merged_at_once() {
    let mut group = Group::new(&["a", "b"], "test -f a && test -f b && pwd >$OUT/where");
    group.make("c", "a", "not the same\n");
    let main = group.head("");
    let heads = [group.head("a"), group.head("b")];

    let asked = |group: &Group, names| Group::asked(TogetherRequest::Try(group.candidates(names)));
    let request = asked(&group, &["a", "b", "c"]);
    let member = |name: &str, conflict| CombinedMember {
        name: name.to_owned(),
        conflict,
    };
    let conflict = |with: &str| Conflict {
        with: vec![with.to_owned()],
        files: vec!["a".to_owned()],
    };
    let answer = |members| {
        ServerReply::Combination(Combination {
            base: "main".to_owned(),
            has_check: true,
            members,
        })
    };
    assert_eq!(
        group.client.request(request),
        answer(vec![
            member("a", None),
            member("b", None),
            member("c", Some(conflict("a"))),
        ])
    );
    // Without the one it conflicts with, the third one can go.
    let request = asked(&group, &["b", "c"]);
    assert_eq!(
        group.client.request(request),
        answer(vec![member("b", None), member("c", None)])
    );
    let request = group.merge(&["a", "b", "c"]);
    let refusal = group.client.expect_error(request).message;
    assert!(
        refusal.contains("c does not go with the others"),
        "{refusal}"
    );
    assert_eq!(group.told(), None);
    assert!(!group.folder().exists());

    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(
        merged,
        MergedTogether {
            repository: "app".to_owned(),
            base: "main".to_owned(),
            names: vec!["a".to_owned(), "b".to_owned()],
            left: Vec::new(),
            round: 0,
            resolved: Vec::new(),
            would_go: Vec::new(),
            looked: Looked::WithoutScanner,
            trouble: String::new(),
        }
    );
    // One merge commit for each, by the user, on what main had.
    let log = ["log", "--first-parent", "--format=%s|%an|%P", "-3"];
    let log = git(&group.app, &log);
    let lines: Vec<&str> = log.lines().collect();
    let first = git(&group.app, &["rev-parse", "HEAD^"]);
    assert_eq!(
        lines[..2],
        [
            format!("Merge branch 'b'|Someone|{first} {}", heads[1]),
            format!("Merge branch 'a'|Someone|{main} {}", heads[0]),
        ]
    );
    assert!(group.app.join("a").exists() && group.app.join("b").exists());
    // They ran in the folder apart, which is gone with the worktrees, their
    // branches and the session of the tests.
    let ran = std::fs::read_to_string(group.directory.0.path().join("out/where"));
    assert_eq!(ran.expect("the tests ran").trim(), text(&group.folder()));
    assert!(!group.folder().exists());
    assert_eq!(group.names(), ["", "c"]);
    assert_eq!(git(&group.app, &["branch", "--list", "a", "b"]), "");
    assert_eq!(group.client.list(), []);
    // The one that was left out has to take it in.
    let blocked = UpdateStep::Blocked("no agent has a session there".to_owned());
    wait_for_update(&mut group.client, "c", Some(&blocked));
}

#[test]
fn the_most_go_together_whatever_the_order_of_the_list() {
    // As on 2026-12-25: the first conflicts with each of two that go
    // together, and nothing was offered.
    let mut group = Group::new(&[], "exit 0");
    let first = "review-in-words-step-1";
    group.make_files(first, &["zoom", "tile"], "in words\n");
    group.make("zoom", "zoom", "zoomed\n");
    group.make("proposal-in-its-tile", "tile", "in its tile\n");
    let names = [first, "zoom", "proposal-in-its-tile"];
    let main = group.head("");
    let heads = [group.head("zoom"), group.head("proposal-in-its-tile")];

    let member = |name: &str, conflict| CombinedMember {
        name: name.to_owned(),
        conflict,
    };
    let conflict = |with: &str, file: &str| Conflict {
        with: vec![with.to_owned()],
        files: vec![file.to_owned()],
    };
    let answer = |members| {
        ServerReply::Combination(Combination {
            base: "main".to_owned(),
            has_check: true,
            members,
        })
    };
    let request = Group::asked(TogetherRequest::Try(group.candidates(&names)));
    assert_eq!(
        group.client.request(request),
        answer(vec![
            member(first, Some(conflict("zoom", "zoom"))),
            member("zoom", None),
            member("proposal-in-its-tile", None),
        ])
    );
    // When the user unticks the last one, the first goes rather than the
    // second: as many go, and it comes first in the list.
    let request = Group::asked(TogetherRequest::Try(group.candidates(&names[..2])));
    assert_eq!(
        group.client.request(request),
        answer(vec![
            member(first, None),
            member("zoom", Some(conflict(first, "zoom"))),
        ])
    );

    // The two that go are merged in the order of the list.
    let request = group.merge(&names[1..]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(merged.names, ["zoom", "proposal-in-its-tile"]);
    let log = ["log", "--first-parent", "--format=%s|%P", "-2"];
    let log = git(&group.app, &log);
    let between = git(&group.app, &["rev-parse", "HEAD^"]);
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        [
            format!("Merge branch 'proposal-in-its-tile'|{between} {}", heads[1]),
            format!("Merge branch 'zoom'|{main} {}", heads[0]),
        ]
    );
    assert_eq!(group.names(), ["", first]);
}

#[test]
fn a_worktree_main_moved_on_from_stays_ready_unless_they_conflict() {
    let mut group = Group::new(&["a", "b"], "test -f a && test -f elsewhere");
    let readiness = |group: &mut Group, name: &str| {
        let worktrees = group.client.worktrees("app");
        let worktree = worktrees.into_iter().find(|worktree| worktree.name == name);
        worktree.and_then(|worktree| worktree.readiness)
    };
    // The daemon has seen where main is.
    assert!(readiness(&mut group, "a").is_some_and(|ready| ready.is_up_to_date()));
    // It moves on with git alone: a file of its own, and one that b wrote
    // too, in other words.
    std::fs::write(group.app.join("elsewhere"), "docs\n").expect("write a file");
    std::fs::write(group.app.join("b"), "not the same\n").expect("write a file");
    git(&group.app, &["add", "elsewhere", "b"]);
    git(&group.app, &["commit", "--quiet", "--message", "elsewhere"]);

    let a = readiness(&mut group, "a").expect("still what was said to be ready");
    assert!(a.behind == 1 && a.goes_with_main, "{a:?}");
    assert!(a.is_ready() && !a.is_up_to_date());
    let b = readiness(&mut group, "b").expect("still what was said to be ready");
    assert!(b.behind == 1 && !b.goes_with_main && !b.is_ready(), "{b:?}");
    // As after a merge made by Gypaete, the agent of the one that conflicts
    // is to be asked, and only that one.
    let blocked = UpdateStep::Blocked("no agent has a session there".to_owned());
    wait_for_update(&mut group.client, "b", Some(&blocked));
    let worktrees = group.client.worktrees("app");
    let a = worktrees.iter().find(|worktree| worktree.name == "a");
    assert_eq!(a.and_then(|a| a.update.clone()), None);

    // Main is not brought forward to it alone: they are tested together.
    let alone = ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "a".to_owned(),
        head: group.head("a"),
        close: Vec::new(),
        delete_branch: true,
    };
    let refusal = group.client.expect_error(alone).message;
    assert!(refusal.contains("moved on since a was ready"), "{refusal}");
    let request = group.merge(&["a"]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(merged.names, ["a"]);
    assert!(group.app.join("a").exists() && group.app.join("elsewhere").exists());
    assert_eq!(group.names(), ["", "b"]);
}

#[test]
fn worktrees_are_not_put_together_when_something_is_in_the_way() {
    let mut group = Group::new(&["a", "b"], "exit 0");
    let main = group.head("");
    let refused = |group: &mut Group, words: &str| {
        let request = group.merge(&["a", "b"]);
        let refusal = group.client.expect_error(request).message;
        assert!(refusal.contains(words), "{refusal}");
        assert_eq!(group.head(""), main);
        assert_eq!(group.told(), None);
        assert!(!group.folder().exists());
    };
    // Looked for before the tests, not after.
    std::fs::write(group.app.join("a"), "mine\n").expect("write a file");
    refused(&mut group, "holds a, which git does not keep");
    std::fs::remove_file(group.app.join("a")).expect("delete it");
    let session = group
        .client
        .create_in_worktree(branch("app", "b"), "exec cat")
        .expect("the session starts");
    refused(&mut group, "was opened in b since");
    group
        .client
        .expect_ok(ClientRequest::CloseSession(session.id));
    let check = group.app.join(".gypaete/check");
    let aside = group.app.join(".gypaete/aside");
    std::fs::rename(&check, &aside).expect("move it");
    refused(&mut group, "is missing");
    std::fs::rename(&aside, &check).expect("move it back");
    git(&group.app, &["config", "user.useConfigOnly", "true"]);
    git(&group.app, &["config", "--unset", "user.email"]);
    refused(&mut group, "email");
}

#[test]
fn a_worktree_that_moves_on_meanwhile_is_merged_as_it_was_and_stays() {
    let mut group = Group::new(&["a", "b"], WAITS);
    let agreed = group.head("b");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let told = group.wait_for(&TogetherStep::Testing);
    assert_eq!(told.base, "main");
    let named: Vec<(&str, u64)> = (told.members.iter())
        .map(|member| (member.name.as_str(), member.commits))
        .collect();
    assert_eq!(named, [("a", 1), ("b", 1)]);
    // Nothing else moves main meanwhile.
    let request = group.merge(&["a"]);
    let refusal = group.client.expect_error(request).message;
    assert!(refusal.contains("being merged already"), "{refusal}");
    let refusal = group.client.expect_error(ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "a".to_owned(),
        head: group.head("a"),
        close: Vec::new(),
        delete_branch: false,
    });
    assert!(refusal.message.contains("being merged"), "{refusal:?}");

    let path = group.directory.worktree("app", "b");
    std::fs::write(path.join("more"), "work\n").expect("write a file");
    git(&path, &["add", "more"]);
    git(&path, &["commit", "--quiet", "--message", "more"]);
    group.let_go("go");
    let merged = group.wait_for_the_merge();
    assert_eq!(
        merged.left,
        ["b stays: it got commits meanwhile, which are not merged"]
    );
    assert_eq!(git(&group.app, &["rev-parse", "HEAD^2"]), agreed);
    assert_eq!(group.names(), ["", "b"]);
}

#[test]
fn a_merge_is_given_up_with_all_that_runs_for_it() {
    let mut group = Group::new(&["a", "b"], "sleep 1000");
    let main = group.head("");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Testing);
    // The step is told before the session that runs the tests is there.
    let deadline = Instant::now() + PATIENCE;
    while group.client.list().is_empty() {
        assert!(Instant::now() < deadline, "the tests were not started");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(group.client.list().len(), 1);
    group
        .client
        .expect_ok(Group::asked(TogetherRequest::Cancel));
    assert_eq!(group.told(), None);
    assert!(!group.folder().exists());
    assert_eq!(group.client.list(), []);
    assert_eq!(group.head(""), main);
    assert_eq!(group.names(), ["", "a", "b"]);
    // Nothing is left to give up, and they can be merged again.
    group
        .client
        .expect_ok(Group::asked(TogetherRequest::Cancel));
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
}

#[test]
fn what_the_main_branch_got_meanwhile_is_tested_too() {
    let mut group = Group::new(&["a", "b"], &format!("echo ran >>$OUT/ran\n{WAITS}"));
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Testing);
    git(
        &group.app,
        &["commit", "--quiet", "--allow-empty", "--message", "other"],
    );
    let other = group.head("");
    group.let_go("go");
    group.wait_for_the_merge();
    assert_eq!(git(&group.app, &["rev-parse", "HEAD^^"]), other);
    let ran = group.directory.0.path().join("out/ran");
    let ran = std::fs::read_to_string(ran).expect("the tests ran");
    assert_eq!(ran, "ran\nran\n");
}

#[test]
fn tests_that_change_what_they_test_have_not_tested_it() {
    let mut group = Group::new(&["a", "b"], "echo more >>README");
    let main = group.head("");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let failed = "the tests changed files that git keeps, README: what was tested is not what \
                  would be merged";
    group.wait_for(&TogetherStep::Failed(failed.to_owned()));
    assert_eq!(group.head(""), main);
}

#[test]
fn an_agent_repairs_what_does_not_work_together_and_the_user_reads_it() {
    let check = "echo looking for fixed\ntest -f fixed || { echo it is not there; exit 3; }";
    let mut group = Group::new(&["a", "b"], check);
    group.client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    let main = group.head("");
    let claude = group.directory.fake_agent();
    let bin = Path::new(&claude).parent().expect("a directory");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let failed = TogetherStep::Failed("exit code 3".to_owned());
    let told = group.wait_for(&failed);
    assert_eq!(group.head(""), main);

    // It is told what went wrong, and what each branch was for.
    let path = std::env::var("PATH").expect("a PATH");
    let repair = StartSession {
        env: vec![("PATH".to_owned(), format!("{}:{path}", bin.display()))],
        size: GridSize::new(200, 40),
        ..StartSession::default()
    };
    let reply = group
        .client
        .request(Group::asked(TogetherRequest::Repair(repair)));
    let ServerReply::Session(agent) = reply else {
        panic!("expected the session of the agent, got {reply:?}");
    };
    assert_eq!(
        (agent.agent.as_str(), agent.worktree.as_str()),
        ("claude", FOLDER)
    );
    let asked = agent.args.last().expect("a message").clone();
    for words in [
        "\n- a: it works\n- b: it works\n",
        "They failed: exit code 3.",
        "looking for fixed\nit is not there",
        " ready ",
    ] {
        assert!(asked.contains(words), "{words:?} is not in {asked}");
    }
    let repairing = group.wait_for(&TogetherStep::Repairing);
    assert_eq!(repairing.agent, Some(agent.id.clone()));

    // What is not committed is not a repair yet.
    let folder = group.folder();
    std::fs::write(folder.join("fixed"), "yes\n").expect("write a file");
    let refusal = group.ready(&folder).expect_err("it is not committed");
    assert!(refusal.message.contains("not committed"), "{refusal:?}");
    git(&folder, &["add", "fixed"]);
    git(&folder, &["commit", "--quiet", "--message", "fix"]);
    let ready = group.ready(&folder).expect("it is ready");
    assert_eq!((ready.branch.as_str(), ready.ahead), ("", 1));

    // The tests are run again, and the user is asked.
    let passed = group.wait_for(&TogetherStep::Passed(String::new()));
    assert_eq!(passed.repairs, 1);
    assert_ne!(passed.tests, told.tests);
    assert_eq!(group.head(""), main);
    // They read what the agent did, and only that.
    let changes = group.client.request(ClientRequest::ListChanges {
        repository: "app".to_owned(),
        name: FOLDER.to_owned(),
    });
    let ServerReply::Changes(changes) = changes else {
        panic!("expected the changes, got {changes:?}");
    };
    let paths: Vec<&str> = changes
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!((paths, changes.commits), (vec!["fixed"], 1));
    let agree = |head: String| Group::asked(TogetherRequest::Agree { head });
    group.client.expect_error(agree(main));
    let fixed = group.head(FOLDER);
    group.client.expect_ok(agree(fixed.clone()));
    group.wait_for_the_merge();
    assert_eq!(group.head(""), fixed);
    assert_eq!(group.client.list(), []);
}

/// Worktrees whose tests failed together and were repaired: the session of
/// the agent that did, a stand-in for Claude Code.
fn repaired() -> (Group, SessionId) {
    let mut group = Group::new(&["a", "b"], "test -f fixed");
    let bin = group.directory.0.path().join("bin");
    write_program(&bin.join("claude"), FAKE_CLAUDE);
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Failed("exit code 1".to_owned()));
    let path = std::env::var("PATH").expect("a PATH");
    let repair = StartSession {
        env: vec![("PATH".to_owned(), format!("{}:{path}", bin.display()))],
        size: GridSize::new(80, 8),
        ..StartSession::default()
    };
    let reply = group
        .client
        .request(Group::asked(TogetherRequest::Repair(repair)));
    let ServerReply::Session(agent) = reply else {
        panic!("expected the session of the agent, got {reply:?}");
    };
    group
        .client
        .report(&agent.id, AgentEvent::new(AgentEventKind::Started));
    group.client.status(&agent.id, Status::Idle);
    commit_a_repair(&mut group, "yes\n");
    (group, agent.id)
}

/// Has the agent that repairs commit this, and say that it is done.
fn commit_a_repair(group: &mut Group, fixed: &str) {
    let folder = group.folder();
    std::fs::write(folder.join("fixed"), fixed).expect("write a file");
    git(&folder, &["add", "fixed"]);
    git(&folder, &["commit", "--quiet", "--message", "fix"]);
    say_repaired(group, Vec::new());
}

/// Has the agent that repairs say that it is done, with these answers to its
/// reviewer.
fn say_repaired(group: &mut Group, answers: Vec<gypaete_proto::PointAnswer>) {
    let folder = group.folder();
    let reply = group.client.request(ClientRequest::MarkReady {
        directory: text(&folder),
        summary: String::new(),
        session: None,
        answers,
        card: Card::default(),
    });
    assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
}

/// The reviewer of what was repaired, once it is there.
fn reviewer_of_the_repair(group: &mut Group) -> SessionId {
    loop {
        let told = group.wait_for(&TogetherStep::Reviewing);
        let reviewer = told.review.and_then(|review| review.session);
        let mut listed = group.client.list().into_iter();
        if let Some(reviewer) = listed.find(|session| Some(&session.id) == reviewer.as_ref()) {
            return reviewer.id;
        }
        // It is being started.
        thread::sleep(Duration::from_millis(5));
    }
}

/// Has the reviewer of a repair say what it found. Returns what it was
/// asked.
fn review_the_repair(group: &mut Group, blocking: bool) -> String {
    say_found(group, verdict(blocking))
}

fn say_found(group: &mut Group, verdict: Verdict) -> String {
    let reviewer = reviewer_of_the_repair(group);
    let sessions = group.client.list();
    let info = sessions.iter().find(|session| session.id == reviewer);
    let info = info.expect("it is listed");
    assert!(info.is_reviewer() && info.worktree == FOLDER, "{info:?}");
    let reply = group.client.request(ClientRequest::Reviewed {
        session: reviewer,
        verdict,
    });
    assert!(
        matches!(&reply, ServerReply::Note(note) if note.starts_with("Taken.")),
        "{reply:?}"
    );
    info.args.join(" ")
}

#[test]
fn what_is_repaired_is_reviewed_before_the_user_is_asked_and_goes_back_to_its_agent() {
    let (mut group, agent) = repaired();
    let main = group.head("");
    let told = review_the_repair(&mut group, true);
    assert!(
        told.contains("what an agent repaired in a folder apart"),
        "{told}"
    );
    assert!(told.contains("- a: it works"), "{told}");
    // Its point is with the agent, which is told of it.
    let returned = group.wait_for(&TogetherStep::Repairing);
    assert_eq!(
        returned.review.map(|review| review.step),
        Some(ReviewStep::Returned)
    );
    let asked = PathBuf::from(format!("{}.asked", text(&group.folder())));
    let deadline = Instant::now() + PATIENCE;
    let said = || std::fs::read_to_string(&asked).unwrap_or_default();
    while !said().contains("It scrolls the wrong way.") {
        assert!(Instant::now() < deadline, "it was not told: {:?}", said());
        thread::sleep(Duration::from_millis(5));
    }
    group
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnStarted));
    commit_a_repair(&mut group, "yes, both\n");
    group
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnEnded));

    // Tested again, and read again by another one.
    let told = review_the_repair(&mut group, false);
    assert!(told.contains("This is review 2 of at most 3"), "{told}");
    let passed = group.wait_for(&TogetherStep::Passed(String::new()));
    let review = passed.review.expect("it was reviewed");
    assert_eq!(review.in_words(), "reviewed · nothing blocks");
    assert_eq!(group.head(""), main);
    let head = group.head(FOLDER);
    let agree = TogetherRequest::Agree { head: head.clone() };
    group.client.expect_ok(Group::asked(agree));
    group.wait_for_the_merge();
    assert_eq!(group.head(""), head);
    assert_eq!(group.client.list(), []);
}

#[test]
fn a_repair_is_reviewed_three_times_and_what_comes_after_is_for_the_user() {
    let (mut group, _) = repaired();
    review_the_repair(&mut group, true);
    let returned = group.wait_for(&TogetherStep::Repairing);
    let found = returned.review.and_then(|review| review.verdict);
    let found = found.expect("it was reviewed");
    let number = found.blocking().next().expect("a point blocks").number;
    // It changes nothing, and says why; its reviewer keeps the point.
    let answer = "The other way is what the user asked for.".to_owned();
    say_repaired(
        &mut group,
        vec![gypaete_proto::PointAnswer {
            number,
            answer: answer.clone(),
        }],
    );
    let mut kept = verdict(true);
    kept.points[0].number = number;
    let told = say_found(&mut group, kept);
    assert!(told.contains(&answer), "{told}");

    // The last review it can have.
    let passed = |group: &mut Group, repairs: u64| loop {
        let told = group.wait_for(&TogetherStep::Passed(String::new()));
        if told.repairs == repairs {
            break told.review;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let review = passed(&mut group, 1).expect("it was reviewed");
    assert_eq!((review.round, review.points_open()), (2, 1));
    commit_a_repair(&mut group, "yes, both\n");
    review_the_repair(&mut group, false);
    let review = passed(&mut group, 2).expect("it was reviewed");
    assert_eq!((review.round, review.points_open()), (3, 0));

    // Nobody reads this one: it is not said to be reviewed.
    commit_a_repair(&mut group, "yes, all of them\n");
    assert_eq!(passed(&mut group, 3), None);
}

#[test]
fn the_review_of_a_repair_outlives_the_daemon_and_nobody_has_to_wait_for_it() {
    let (mut group, _) = repaired();
    let before = reviewer_of_the_repair(&mut group);
    drop(group.daemon.take());
    group.daemon = Some(group.directory.start());
    group.client = group.directory.client();
    group.client.expect_ok(ClientRequest::Subscribe);
    let told = group.wait_for(&TogetherStep::Reviewing);
    assert_eq!(
        told.review.and_then(|review| review.session),
        Some(before.clone())
    );

    // Its reviewer is closed: the user is asked, and told that nobody read it.
    group.client.expect_ok(ClientRequest::CloseSession(before));
    let passed = group.wait_for(&TogetherStep::Passed(String::new()));
    let step = passed.review.map(|review| review.step);
    assert!(matches!(step, Some(ReviewStep::Void(_))), "{step:?}");

    // Another one, merged while it is read.
    let (mut group, _) = repaired();
    reviewer_of_the_repair(&mut group);
    let head = group.head(FOLDER);
    let agree = TogetherRequest::Agree { head: head.clone() };
    group.client.expect_ok(Group::asked(agree));
    group.wait_for_the_merge();
    assert_eq!(group.head(""), head);
    assert_eq!(group.client.list(), []);
}

#[test]
fn a_test_that_fails_now_and_then_needs_no_reading() {
    let check = "if [ -e $OUT/once ]; then exit 0; fi\ntouch $OUT/once\nexit 1";
    let mut group = Group::new(&["a", "b"], check);
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Failed("exit code 1".to_owned()));
    let tested = group.head(FOLDER);
    let folder = group.folder();
    let ready = group.ready(&folder).expect("it is ready");
    assert_eq!(ready.ahead, 0);
    group.wait_for_the_merge();
    assert_eq!(group.head(""), tested);
}

#[test]
fn a_daemon_that_starts_goes_on_with_a_merge_and_asks_before_main_moves() {
    let mut group = Group::new(&["a", "b"], WAITS);
    let main = group.head("");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let tests = group.wait_for(&TogetherStep::Testing).tests;
    let tests = tests.expect("the tests have a session");

    // They end while no daemon runs.
    drop(group.daemon.take());
    group.let_go("go");
    let restart = |group: &mut Group| {
        group.daemon = Some(group.directory.start());
        group.client = group.directory.client();
        group.client.expect_ok(ClientRequest::Subscribe);
    };
    let deadline = Instant::now() + PATIENCE;
    let host = group.directory.0.host_socket(&tests).expect("a socket");
    loop {
        // The host says that its program ended to whoever connects to it.
        let mut stream = UnixStream::connect(&host).expect("connect to the host");
        handshake::connect(&mut stream, Protocol::Host, "test").expect("handshake");
        let mut messages = Receiver::<_, gypaete_proto::HostMessage>::new(BufReader::new(stream));
        let said = messages.receive().expect("a message of the host");
        if matches!(said, gypaete_proto::HostMessage::Info(info) if info.exit.is_some()) {
            break;
        }
        assert!(Instant::now() < deadline, "the tests did not end");
        thread::sleep(Duration::from_millis(5));
    }
    restart(&mut group);
    let why = "they ended while Gypaete did not run";
    group.wait_for(&TogetherStep::Passed(why.to_owned()));
    assert_eq!(group.head(""), main);
    // It is still known after another one.
    drop(group.daemon.take());
    restart(&mut group);
    group.wait_for(&TogetherStep::Passed(why.to_owned()));
    let agree = TogetherRequest::Agree {
        head: group.head(FOLDER),
    };
    group.client.expect_ok(Group::asked(agree));
    group.wait_for_the_merge();
    assert_eq!(group.names(), [""]);
}

#[test]
fn an_agent_is_asked_to_write_the_script_that_is_missing() {
    let mut group = Group::new(&[], "exit 0");
    let claude = group.directory.fake_agent();
    let bin = Path::new(&claude).parent().expect("a directory");
    let path = std::env::var("PATH").expect("a PATH");
    let start = StartSession {
        env: vec![("PATH".to_owned(), format!("{}:{path}", bin.display()))],
        size: GridSize::new(200, 40),
        ..StartSession::default()
    };
    let reply = group
        .client
        .request(Group::asked(TogetherRequest::WriteCheck(start)));
    let ServerReply::Session(session) = reply else {
        panic!("expected the session, got {reply:?}");
    };
    assert_eq!(session.worktree, "check-script");
    let asked = session.args.last().expect("a message");
    assert!(asked.contains("`.gypaete/check`"), "{asked}");
}

/// What is asked in one repository, once something changed.
fn questions(client: &mut TestClient) -> Vec<Question> {
    match client.request(ClientRequest::Questions(QuestionRequest::List)) {
        ServerReply::Questions(list) => list.questions,
        other => panic!("not what is asked: {other:?}"),
    }
}

/// Waits until a question is this far.
fn wait_for_question(client: &mut TestClient, id: u64, step: &QuestionStep) {
    loop {
        let all = questions(client);
        let question = all.iter().find(|question| question.id == id);
        if question.expect("it is there").step == *step {
            return;
        }
        client.event(|event| *event == ServerEvent::QuestionsChanged);
    }
}

#[test]
fn a_question_is_answered_after_the_daemon_was_started_again() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let here = client
        .try_create(CreateSession {
            program: claude,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", "here")),
            ..CreateSession::default()
        })
        .expect("the agent starts")
        .id;
    client.report(&here, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&here, Status::Working);

    let about = ClientRequest::Questions;
    let ask = about(QuestionRequest::Ask {
        session: here.clone(),
        ask: Ask {
            title: "Merge together".to_owned(),
            queries: vec![Query {
                text: "One commit each?".to_owned(),
                choices: vec!["Yes".to_owned(), "No".to_owned()],
                ..Query::default()
            }],
            document: Some(Document {
                name: "0043.md".to_owned(),
                text: "# One panel".to_owned(),
                ..Document::default()
            }),
            ..Ask::default()
        },
    });
    let ServerReply::Number(id) = client.request(ask) else {
        panic!("it has no number");
    };
    // It is on disk by then: a daemon that ends loses nothing.
    client.event(|event| *event == ServerEvent::QuestionsChanged);
    drop(daemon);
    let daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let asked = questions(&mut client);
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].id, &*asked[0].worktree), (id, "here"));
    assert!(asked[0].is_open());
    let document = client.request(about(QuestionRequest::ReadDocument(id)));
    assert!(
        matches!(&document, ServerReply::Document(document) if document.text == "# One panel"),
        "{document:?}"
    );

    client.expect_ok(about(QuestionRequest::Answer {
        id,
        answers: vec![QueryAnswer {
            choice: Some(1),
            note: "Not yet.".to_owned(),
        }],
        to: Some(here.clone()),
    }));
    let held = QuestionStep::Held("its agent is at work".to_owned());
    wait_for_question(&mut client, id, &held);
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    client.report(&here, AgentEvent::new(AgentEventKind::TurnEnded));
    wait_for_question(&mut client, id, &QuestionStep::Written);
    let file = directory.data_dir().join("worktrees/app/here.asked");
    let deadline = Instant::now() + PATIENCE;
    let said = loop {
        let said = std::fs::read_to_string(&file).unwrap_or_default();
        if said.ends_with("\r\n") {
            break said;
        }
        assert!(Instant::now() < deadline, "it was not told: {said:?}");
        std::thread::sleep(Duration::from_millis(5));
    };
    let start = format!("The user answered question {id}, ");
    assert!(said.starts_with(&start), "{said:?}");
    let end =
        ": \x1b[200~Merge together\n\nOne commit each?\nAnswer: No\nNote: Not yet.\x1b[201~\r\n";
    assert!(said.ends_with(end), "{said:?}");
    client.report(&here, AgentEvent::new(AgentEventKind::TurnStarted));
    wait_for_question(&mut client, id, &QuestionStep::Taken);

    // One whose session is closed is still there.
    let follow = about(QuestionRequest::Follow {
        session: Some(here.clone()),
        repository: String::new(),
        text: "Try the icon".to_owned(),
    });
    client.expect_ok(follow);
    client.expect_ok(ClientRequest::CloseSession(here.clone()));
    let refusal = client.expect_error(about(QuestionRequest::Ask {
        session: here,
        ask: Ask::default(),
    }));
    assert_eq!(refusal.code, ErrorCode::NotFound);
    assert_eq!(questions(&mut client).len(), 1);
    let unknown = about(QuestionRequest::ReadDocument(id + 9));
    assert_eq!(client.expect_error(unknown).code, ErrorCode::NotFound);
}

/// Asks the user something from a session.
fn ask_from(client: &mut TestClient, session: &SessionId, title: &str) -> u64 {
    let ask = QuestionRequest::Ask {
        session: session.clone(),
        ask: Ask {
            title: title.to_owned(),
            queries: vec![Query {
                text: "Which one?".to_owned(),
                choices: vec!["Red".to_owned(), "Blue".to_owned()],
                ..Query::default()
            }],
            ..Ask::default()
        },
    };
    match client.request(ClientRequest::Questions(ask)) {
        ServerReply::Number(id) => id,
        other => panic!("it has no number: {other:?}"),
    }
}

impl Group {
    /// Asks something from a worktree, in a session that is closed since.
    fn ask(&mut self, name: &str, title: &str) -> u64 {
        let session = self
            .client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts")
            .id;
        let id = ask_from(&mut self.client, &session, title);
        self.client.expect_ok(ClientRequest::CloseSession(session));
        id
    }

    fn merge_knowing(&self, names: &[&str], unanswered: &[u64]) -> ClientRequest {
        Self::asked(TogetherRequest::Merge(MergeTogether {
            worktrees: self.candidates(names),
            delete_branches: true,
            start: start(),
            unanswered: unanswered.to_vec(),
            ..MergeTogether::default()
        }))
    }

    fn put_away(&mut self, id: u64) {
        self.client
            .expect_ok(ClientRequest::Questions(QuestionRequest::Change {
                id,
                change: QuestionChange::PutAway,
            }));
    }
}

#[test]
fn a_worktree_with_a_question_open_goes_with_others_only_if_the_user_knew() {
    let mut group = Group::new(&["a", "b"], "exit 0");
    let main = group.head("");
    let id = group.ask("b", "Which color?");
    let request = group.merge(&["a", "b"]);
    let refusal = group.client.expect_error(request).message;
    assert!(refusal.contains("b asks you something"), "{refusal}");
    assert!(refusal.contains("Which color?"), "{refusal}");
    assert_eq!((group.head(""), group.told()), (main, None));
    // They ticked it on purpose.
    let request = group.merge_knowing(&["a", "b"], &[id]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(merged.names, ["a", "b"]);
    assert_eq!(group.names(), [""]);
    // Which the dry run does not take for one that needed nobody.
    let noted = std::fs::read_to_string(group.directory.data_dir().join("dry-run.jsonl"));
    let noted = noted.expect("they are noted");
    let of = |name: &str| {
        let is_it = |line: &&str| line.contains(&format!(r#""worktree":"{name}""#));
        noted.lines().find(is_it).expect("it is noted")
    };
    assert!(of("b").contains("asked something that was not answered"));
    assert!(!of("a").contains("asked something that was not answered"));
}

#[test]
fn what_is_asked_while_the_tests_run_has_the_user_asked_before_main_moves() {
    let mut group = Group::new(&["a", "b"], WAITS);
    let main = group.head("");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Testing);
    group.ask("b", "Which color?");
    group.let_go("go");
    let why = "b asked you something meanwhile: Which color?";
    group.wait_for(&TogetherStep::Passed(why.to_owned()));
    assert_eq!(group.head(""), main);
    // They merge it all the same, and are not asked twice when it is tested
    // again.
    git(
        &group.app,
        &["commit", "--quiet", "--allow-empty", "--message", "other"],
    );
    let agree = TogetherRequest::Agree {
        head: group.head(FOLDER),
    };
    group.client.expect_ok(Group::asked(agree));
    assert_eq!(group.wait_for_the_merge().names, ["a", "b"]);
}

#[test]
fn a_question_that_is_put_away_meanwhile_holds_nothing_back() {
    let mut group = Group::new(&["a", "b"], WAITS);
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Testing);
    let id = group.ask("b", "Which color?");
    group.put_away(id);
    group.let_go("go");
    assert_eq!(group.wait_for_the_merge().names, ["a", "b"]);
}

#[test]
fn a_question_answered_before_the_tests_end_holds_nothing_back() {
    let mut group = Group::new(&["a", "b"], WAITS);
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    group.wait_for(&TogetherStep::Testing);
    let session = group
        .client
        .create_in_worktree(branch("app", "b"), "exec cat")
        .expect("the session starts")
        .id;
    let id = ask_from(&mut group.client, &session, "Which color?");
    let answered = QuestionRequest::AnsweredInTerminal {
        session: session.clone(),
        id,
        answer: "Red".to_owned(),
    };
    group.client.expect_ok(ClientRequest::Questions(answered));
    group.client.expect_ok(ClientRequest::CloseSession(session));
    group.let_go("go");
    assert_eq!(group.wait_for_the_merge().names, ["a", "b"]);
}

#[test]
fn an_agent_that_says_ready_is_told_of_its_question_that_waits() {
    let mut group = Group::new(&["a"], "exit 0");
    let session = group
        .client
        .create_in_worktree(branch("app", "a"), "exec cat")
        .expect("the session starts")
        .id;
    let path = group.directory.worktree("app", "a");
    let ready = |group: &mut Group| {
        let reply = group.client.request(ClientRequest::MarkReady {
            directory: text(&path),
            summary: String::new(),
            session: Some(session.clone()),
            answers: Vec::new(),
            card: Card::default(),
        });
        match reply {
            // It is said, and not refused.
            ServerReply::Comparison(comparison) => comparison.unanswered,
            other => panic!("expected a comparison, got {other:?}"),
        }
    };
    let id = ask_from(&mut group.client, &session, "Which color?");
    assert_eq!(ready(&mut group), [id]);
    group.put_away(id);
    assert_eq!(ready(&mut group), [0; 0]);
}

#[test]
fn what_agents_say_of_their_limits_is_kept_for_their_account() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    let mut watcher = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);
    let listed = |client: &mut TestClient| match client.request(ClientRequest::ListUsage) {
        ServerReply::Usage(usage) => usage,
        other => panic!("expected the usage, got {other:?}"),
    };
    assert_eq!(listed(&mut client), []);

    let said = |mark: &str, used_percent: f64| Usage {
        agent: "claude".to_owned(),
        limits: vec![UsageLimit {
            minutes: UsageLimit::FIVE_HOURS,
            used_percent,
            resets_at: 1_798_161_000,
        }],
        mark: mark.to_owned(),
        told_at: 0,
    };
    let report = |client: &mut TestClient, session: &SessionId, usage: Usage| {
        client.request(ClientRequest::ReportUsage {
            session: session.clone(),
            usage,
        })
    };
    let first = client.create_agent(&agent, &[], "").expect("starts").id;
    let second = client.create_agent(&agent, &[], "").expect("starts").id;
    assert_eq!(report(&mut client, &first, said("a", 20.)), ServerReply::Ok);
    watcher.event(|event| *event == ServerEvent::UsageChanged);
    assert_eq!(
        report(&mut client, &second, said("b", 30.)),
        ServerReply::Ok
    );
    watcher.event(|event| *event == ServerEvent::UsageChanged);
    // The first one says again what it said: it is older than what the
    // second one said, and is not news.
    assert_eq!(report(&mut client, &first, said("a", 20.)), ServerReply::Ok);
    let usage = listed(&mut watcher);
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].limits, said("", 30.).limits);
    assert!(usage[0].told_at > 0 && usage[0].mark.is_empty());

    // A session speaks only for the agent it runs.
    let shell = client.create("cat").id;
    let refused = report(&mut client, &shell, said("c", 1.));
    assert!(matches!(refused, ServerReply::Error(_)), "{refused:?}");
    let mut codex = said("c", 1.);
    codex.agent = "codex".to_owned();
    let refused = report(&mut client, &first, codex);
    assert!(matches!(refused, ServerReply::Error(_)), "{refused:?}");
    assert_eq!(listed(&mut client), usage);
    for session in [first, second, shell] {
        client.expect_ok(ClientRequest::CloseSession(session));
    }
}

#[test]
fn a_set_goes_on_by_itself_through_its_conflicts_within_bounds() {
    let directory = TestDir::new();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Someone"]);
    git(&app, &["config", "user.email", "someone@example.invalid"]);
    write_program(&app.join(".gypaete/check"), "#!/bin/sh\nexit 0\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "check"]);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let at_rest = |client: &mut TestClient, session: &SessionId, kind, status| {
        client.report(session, AgentEvent::new(kind));
        client.status(session, status);
    };
    let ready = |client: &mut TestClient, name: &str, session: &SessionId| {
        let mark = ClientRequest::MarkReady {
            directory: text(&directory.worktree("app", name)),
            summary: String::new(),
            session: Some(session.clone()),
            answers: Vec::new(),
            card: Card::default(),
        };
        let reply = client.request(mark);
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    };
    let asked = |name: &str| {
        let file = directory.data_dir().join("worktrees/app");
        std::fs::read_to_string(file.join(format!("{name}.asked"))).unwrap_or_default()
    };
    let wait_until_asked = |name: &str| {
        let deadline = Instant::now() + PATIENCE;
        while asked(name).is_empty() {
            assert!(Instant::now() < deadline, "{name} was not asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = asked(name);
        assert!(said.contains("in one merge commit"), "{said:?}");
    };
    let head = |name: &str| git(&directory.worktree("app", name), &["rev-parse", "HEAD"]);

    // All three write the same file: b and c conflict with a.
    let mut sessions = Vec::new();
    for name in ["a", "b", "c"] {
        let session = client
            .try_create(CreateSession {
                program: claude.clone(),
                env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                cwd: "/".to_owned(),
                size: GridSize::new(80, 8),
                worktree: Some(branch("app", name)),
                ..CreateSession::default()
            })
            .expect("the agent starts");
        let path = directory.worktree("app", name);
        std::fs::write(path.join("notes"), format!("{name}\n")).expect("write a file");
        git(&path, &["add", "notes"]);
        git(&path, &["commit", "--quiet", "--message", name]);
        at_rest(
            &mut client,
            &session.id,
            AgentEventKind::Started,
            Status::Idle,
        );
        ready(&mut client, name, &session.id);
        sessions.push(session.id);
    }
    let [_, b, c] = &sessions[..] else {
        unreachable!("three of them");
    };
    let candidate = |name: &str| Candidate {
        name: name.to_owned(),
        head: head(name),
    };
    client.expect_ok(ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Merge(MergeTogether {
            worktrees: vec![candidate("a")],
            close: sessions.clone(),
            delete_branches: true,
            start: start(),
            then: vec![candidate("b"), candidate("c")],
            unanswered: Vec::new(),
            seen: Vec::new(),
        }),
    });
    let merged_event = |client: &mut TestClient| {
        let is_it = |event: &ServerEvent| matches!(event, ServerEvent::MergedTogether(_));
        match client.event(is_it) {
            ServerEvent::MergedTogether(merged) => merged,
            other => unreachable!("{other:?}"),
        }
    };
    let merged = merged_event(&mut client);
    assert_eq!((merged.names, merged.round), (vec!["a".to_owned()], 0));

    // Both are asked at once, rather than one after the other.
    wait_until_asked("b");
    wait_until_asked("c");

    // One resolves the conflict and nothing else; the other changes more in
    // its merge.
    for (name, session) in [("b", b), ("c", c)] {
        at_rest(
            &mut client,
            session,
            AgentEventKind::TurnStarted,
            Status::Working,
        );
        let path = directory.worktree("app", name);
        let merging = std::process::Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(["merge", "--quiet", "--no-edit", "main"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs");
        assert!(!merging.status.success(), "it conflicts");
        std::fs::write(path.join("notes"), "a\nb and c\n").expect("write a file");
        git(&path, &["add", "notes"]);
        if name == "c" {
            std::fs::write(path.join("extra"), "more\n").expect("write a file");
            git(&path, &["add", "extra"]);
        }
        git(&path, &["commit", "--quiet", "--no-edit"]);
        ready(&mut client, name, session);
    }
    for session in [b, c] {
        at_rest(
            &mut client,
            session,
            AgentEventKind::TurnEnded,
            Status::Done,
        );
    }

    let merged = merged_event(&mut client);
    assert_eq!(
        merged,
        MergedTogether {
            repository: "app".to_owned(),
            base: "main".to_owned(),
            names: vec!["b".to_owned()],
            left: Vec::new(),
            round: 1,
            resolved: vec!["b: its agent resolved notes".to_owned()],
            would_go: Vec::new(),
            looked: Looked::WithoutScanner,
            trouble: String::new(),
        }
    );
    let kept = "its merge of main changed extra besides what conflicted";
    wait_for_update(&mut client, "c", Some(&UpdateStep::Kept(kept.to_owned())));
    // It stays, ready for the user to merge.
    let worktrees = client.worktrees("app");
    let names: Vec<&str> = worktrees
        .iter()
        .map(|worktree| worktree.name.as_str())
        .collect();
    assert_eq!(names, ["", "c"]);
    client.expect_ok(ClientRequest::CloseSession(c.clone()));
}

#[test]
fn the_agent_of_a_set_of_one_whose_check_fails_is_asked_once() {
    let directory = TestDir::new();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Someone"]);
    git(&app, &["config", "user.email", "someone@example.invalid"]);
    let check = "#!/bin/sh\necho checking\n! grep -q broken notes\n";
    write_program(&app.join(".gypaete/check"), check);
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "check"]);
    let _daemon = directory.start();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    client.expect_ok(ClientRequest::Subscribe);
    let at_rest = |client: &mut TestClient, session: &SessionId, kind, status| {
        client.report(session, AgentEvent::new(kind));
        client.status(session, status);
    };
    let ready = |client: &mut TestClient, name: &str, session: &SessionId| {
        let mark = ClientRequest::MarkReady {
            directory: text(&directory.worktree("app", name)),
            summary: String::new(),
            session: Some(session.clone()),
            answers: Vec::new(),
            card: Card::default(),
        };
        let reply = client.request(mark);
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    };
    let asked = |name: &str| {
        let file = directory.data_dir().join("worktrees/app");
        std::fs::read_to_string(file.join(format!("{name}.asked"))).unwrap_or_default()
    };
    let wait_until = |name: &str, words: &str| {
        let deadline = Instant::now() + PATIENCE;
        while !asked(name).contains(words) {
            assert!(
                Instant::now() < deadline,
                "{name} was not asked: {:?}",
                asked(name)
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let head = |name: &str| git(&directory.worktree("app", name), &["rev-parse", "HEAD"]);

    let mut sessions = Vec::new();
    for name in ["a", "b"] {
        let session = client
            .try_create(CreateSession {
                program: claude.clone(),
                env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                cwd: "/".to_owned(),
                size: GridSize::new(80, 8),
                worktree: Some(branch("app", name)),
                ..CreateSession::default()
            })
            .expect("the agent starts");
        let path = directory.worktree("app", name);
        std::fs::write(path.join("notes"), format!("{name}\n")).expect("write a file");
        git(&path, &["add", "notes"]);
        git(&path, &["commit", "--quiet", "--message", name]);
        at_rest(
            &mut client,
            &session.id,
            AgentEventKind::Started,
            Status::Idle,
        );
        ready(&mut client, name, &session.id);
        sessions.push(session.id);
    }
    let b = sessions[1].clone();
    let candidate = |name: &str| Candidate {
        name: name.to_owned(),
        head: head(name),
    };
    client.expect_ok(ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Merge(MergeTogether {
            worktrees: vec![candidate("a")],
            close: sessions.clone(),
            delete_branches: true,
            start: start(),
            then: vec![candidate("b")],
            unanswered: Vec::new(),
            seen: Vec::new(),
        }),
    });
    wait_until("b", "in one merge commit");

    // Its resolution keeps to the bounds, and breaks the tests.
    at_rest(
        &mut client,
        &b,
        AgentEventKind::TurnStarted,
        Status::Working,
    );
    let path = directory.worktree("app", "b");
    let merging = std::process::Command::new("git")
        .arg("-C")
        .arg(&path)
        .args(["merge", "--quiet", "--no-edit", "main"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(!merging.status.success(), "it conflicts");
    std::fs::write(path.join("notes"), "a\nbroken\n").expect("write a file");
    git(&path, &["add", "notes"]);
    git(&path, &["commit", "--quiet", "--no-edit"]);
    ready(&mut client, "b", &b);
    at_rest(&mut client, &b, AgentEventKind::TurnEnded, Status::Done);

    // Its agent is told what the check printed, in its worktree, and the
    // merge is given up: main did not move.
    let kept = "the check failed once it was put together with main: its agent was asked to \
                repair it";
    wait_for_update(&mut client, "b", Some(&UpdateStep::Kept(kept.to_owned())));
    wait_until("b", "the tests failed: exit code 1");
    wait_until("b", "checking");
    let names = |client: &mut TestClient| {
        let worktrees = client.worktrees("app");
        let names: Vec<String> = worktrees
            .into_iter()
            .map(|worktree| worktree.name)
            .collect();
        names
    };
    let deadline = Instant::now() + PATIENCE;
    while names(&mut client) != ["", "b"] {
        assert!(Instant::now() < deadline, "the merge is still there");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(git(&app, &["log", "--format=%s", "-1"]), "Merge branch 'a'");
    client.expect_ok(ClientRequest::CloseSession(b));
}

#[test]
fn a_worktree_that_is_ready_says_whose_way_its_merge_is_in() {
    let mut group = Group::new(&["a"], "true");
    // Two at work: one wrote the same file in other words, one another file.
    let at_work = |group: &mut Group, name: &str, file: &str| {
        let session = group
            .client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
        let path = group.directory.worktree("app", name);
        std::fs::write(path.join(file), "other words\n").expect("write a file");
        git(&path, &["add", file]);
        git(&path, &["commit", "--quiet", "--message", name]);
        group
            .client
            .expect_ok(ClientRequest::CloseSession(session.id));
        path
    };
    let w = at_work(&mut group, "w", "a");
    at_work(&mut group, "x", "x");
    // What git was not asked yet is not told, then told once it answered.
    let in_the_way = |group: &mut Group| loop {
        let worktrees = group.client.worktrees("app");
        let a = worktrees.iter().find(|worktree| worktree.name == "a");
        let readiness = a.and_then(|a| a.readiness.clone()).expect("a is ready");
        if let Some(names) = readiness.in_the_way_of {
            return names;
        }
        group
            .client
            .event(|event| *event == ServerEvent::WorktreesChanged);
    };
    assert_eq!(in_the_way(&mut group), ["w"]);
    // Its agent takes it in: it is in nobody's way any more.
    git(&w, &["merge", "--quiet", "--strategy-option=theirs", "a"]);
    assert_eq!(in_the_way(&mut group), Vec::<String>::new());
    // The worktree at work is not told of: it is not ready.
    let worktrees = group.client.worktrees("app");
    let x = worktrees.iter().find(|worktree| worktree.name == "x");
    assert_eq!(x.and_then(|x| x.readiness.clone()), None);
}

/// Worktrees of a repository that all write the same file, each with a
/// stand-in for Claude Code, for the sets that go on through their
/// conflicts (ADR 0056).
struct Conflicting {
    directory: TestDir,
    daemon: Option<Daemon>,
    client: TestClient,
    app: PathBuf,
    sessions: Vec<(String, SessionId)>,
}

impl Conflicting {
    /// `check` is the whole script that runs the tests. Nothing is reviewed.
    fn new(names: &[&str], check: &str) -> Self {
        Self::with_reviews(names, check, false)
    }

    /// The same, where what is ready is reviewed or not.
    fn with_reviews(names: &[&str], check: &str, on: bool) -> Self {
        let directory = TestDir::new();
        let app = directory.repository("app");
        git(&app, &["config", "user.name", "Someone"]);
        git(&app, &["config", "user.email", "someone@example.invalid"]);
        write_program(&app.join(".gypaete/check"), check);
        git(&app, &["add", "."]);
        git(&app, &["commit", "--quiet", "--message", "check"]);
        let daemon = directory.start();
        let mut client = directory.client();
        client.add_repository(&app, "").expect("added");
        client.expect_ok(ClientRequest::SetReview {
            repository: "app".to_owned(),
            on,
        });
        let claude = text(&write_program(
            &directory.0.path().join("bin").join("claude"),
            FAKE_CLAUDE,
        ));
        client.expect_ok(ClientRequest::Subscribe);
        let mut trial = Self {
            directory,
            daemon: Some(daemon),
            client,
            app,
            sessions: Vec::new(),
        };
        for name in names {
            let session = trial
                .client
                .try_create(CreateSession {
                    program: claude.clone(),
                    env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                    cwd: "/".to_owned(),
                    size: GridSize::new(80, 8),
                    worktree: Some(branch("app", name)),
                    ..CreateSession::default()
                })
                .expect("the agent starts");
            let path = trial.path(name);
            std::fs::write(path.join("notes"), format!("{name}\n")).expect("write a file");
            git(&path, &["add", "notes"]);
            git(&path, &["commit", "--quiet", "--message", name]);
            trial.turn(&session.id, AgentEventKind::Started, Status::Idle);
            trial.ready(name, &session.id);
            trial.sessions.push(((*name).to_owned(), session.id));
        }
        trial
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.worktree("app", name)
    }

    fn session(&self, name: &str) -> SessionId {
        let mut sessions = self.sessions.iter();
        let found = sessions.find(|(known, _)| known == name);
        found.expect("a worktree of the trial").1.clone()
    }

    fn turn(&mut self, session: &SessionId, kind: AgentEventKind, status: Status) {
        self.client.report(session, AgentEvent::new(kind));
        self.client.status(session, status);
    }

    fn ready(&mut self, name: &str, session: &SessionId) {
        let mark = ClientRequest::MarkReady {
            directory: text(&self.path(name)),
            summary: String::new(),
            session: Some(session.clone()),
            answers: Vec::new(),
            card: Card::default(),
        };
        let reply = self.client.request(mark);
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    }

    /// Merges `first`, and `then` once their agents resolved their conflicts.
    fn merge(&mut self, first: &[&str], then: &[&str]) {
        let candidates = |names: &[&str]| -> Vec<Candidate> {
            let one = |name: &&str| Candidate {
                name: (*name).to_owned(),
                head: git(&self.path(name), &["rev-parse", "HEAD"]),
            };
            names.iter().map(one).collect()
        };
        let request = ClientRequest::Together {
            repository: "app".to_owned(),
            request: TogetherRequest::Merge(MergeTogether {
                worktrees: candidates(first),
                close: self.sessions.iter().map(|(_, id)| id.clone()).collect(),
                delete_branches: true,
                start: start(),
                then: candidates(then),
                unanswered: Vec::new(),
                seen: Vec::new(),
            }),
        };
        self.client.expect_ok(request);
    }

    fn merged(&mut self) -> MergedTogether {
        let is_it = |event: &ServerEvent| matches!(event, ServerEvent::MergedTogether(_));
        match self.client.event(is_it) {
            ServerEvent::MergedTogether(merged) => merged,
            other => unreachable!("{other:?}"),
        }
    }

    /// What was typed to the agent of a worktree.
    fn asked(&self, name: &str) -> String {
        let file = self.directory.data_dir().join("worktrees/app");
        std::fs::read_to_string(file.join(format!("{name}.asked"))).unwrap_or_default()
    }

    fn wait_until_asked(&self, name: &str, words: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.asked(name).contains(words) {
            assert!(Instant::now() < deadline, "{name}: {:?}", self.asked(name));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Has the agent of a worktree begin a turn, take main in, resolve the
    /// conflict with `notes`, commit, and say that it is ready, as Claude
    /// Code does: before its turn ends.
    fn resolve(&mut self, name: &str, notes: &str) {
        let session = self.session(name);
        self.turn(&session, AgentEventKind::TurnStarted, Status::Working);
        let path = self.path(name);
        let merging = Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(["merge", "--quiet", "--no-edit", "main"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs");
        assert!(!merging.status.success(), "it conflicts");
        std::fs::write(path.join("notes"), notes).expect("write a file");
        git(&path, &["add", "notes"]);
        git(&path, &["commit", "--quiet", "--no-edit"]);
        self.ready(name, &session);
    }

    /// Has the reviewer of a worktree, once it is there, say what it found.
    /// Returns what it was asked.
    fn reviewed(&mut self, name: &str, blocking: bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        let reviewer = loop {
            let sessions = self.client.list().into_iter();
            let found = sessions
                .filter(|session| session.worktree == name && session.is_reviewer())
                .max_by_key(|session| session.id.as_str().parse::<u64>().ok());
            if let Some(found) = found {
                break found;
            }
            assert!(Instant::now() < deadline, "{name} has no reviewer");
            std::thread::sleep(Duration::from_millis(5));
        };
        let reply = self.client.request(ClientRequest::Reviewed {
            session: reviewer.id,
            verdict: verdict(blocking),
        });
        assert!(
            matches!(&reply, ServerReply::Note(note) if note.starts_with("Taken.")),
            "{reply:?}"
        );
        reviewer.args.join(" ")
    }

    /// A set of two that conflict, both reviewed, where the first is merged
    /// and the agent of the second resolved the conflict.
    fn resolved_and_reviewed() -> Self {
        let mut trial = Self::with_reviews(&["a", "b"], "#!/bin/sh\nexit 0\n", true);
        for name in ["a", "b"] {
            trial.reviewed(name, false);
        }
        trial.merge(&["a"], &["b"]);
        assert_eq!(trial.merged().round, 0);
        trial.wait_until_asked("b", "in one merge commit");
        trial.resolve("b", "b\n");
        trial.end_turn("b");
        trial
    }

    fn end_turn(&mut self, name: &str) {
        let session = self.session(name);
        self.turn(&session, AgentEventKind::TurnEnded, Status::Done);
    }

    /// Has another daemon take the place of the one that runs.
    fn restart(&mut self) {
        drop(self.daemon.take());
        self.daemon = Some(self.directory.start());
        self.client = self.directory.client();
        self.client.expect_ok(ClientRequest::Subscribe);
    }
    fn update(&mut self, name: &str) -> Option<UpdateStep> {
        let worktrees = self.client.worktrees("app");
        let worktree = worktrees.into_iter().find(|worktree| worktree.name == name);
        worktree.and_then(|worktree| worktree.update.map(|update| update.step))
    }

    fn names(&mut self) -> Vec<String> {
        let worktrees = self.client.worktrees("app").into_iter();
        worktrees.map(|worktree| worktree.name).collect()
    }
}

#[test]
fn a_set_waits_for_the_agent_that_resolved_to_end_its_turn() {
    let mut trial = Conflicting::new(&["a", "b"], "#!/bin/sh\nexit 0\n");
    trial.merge(&["a"], &["b"]);
    assert_eq!(trial.merged().round, 0);
    trial.wait_until_asked("b", "in one merge commit");

    trial.resolve("b", "a\nb\n");
    // What it does until the end of its turn would not be merged: the set
    // waits for it, and does not leave it out.
    for _ in 0..3 {
        let update = trial.update("b");
        assert!(!matches!(update, Some(UpdateStep::Kept(_))), "{update:?}");
    }
    assert_eq!(trial.names(), ["", "b"]);
    trial.end_turn("b");
    let merged = trial.merged();
    // It went with its agent, which was asked once.
    assert_eq!(merged.left, Vec::<String>::new());
    assert_eq!(trial.names(), [""]);
    assert_eq!(trial.asked("b").matches("in one merge commit").count(), 1);
    assert_eq!((merged.names, merged.round), (vec!["b".to_owned()], 1));
    assert_eq!(
        git(&trial.app, &["log", "--format=%s", "-1"]),
        "Merge branch 'b'"
    );
}

#[test]
fn what_its_agent_asked_as_it_resolved_keeps_a_worktree_from_going_by_itself() {
    let mut trial = Conflicting::new(&["a", "b"], "#!/bin/sh\nexit 0\n");
    trial.merge(&["a"], &["b"]);
    assert_eq!(trial.merged().round, 0);
    trial.wait_until_asked("b", "in one merge commit");
    let session = trial.session("b");
    trial.resolve("b", "a\nb\n");
    ask_from(&mut trial.client, &session, "Which color?");
    trial.end_turn("b");
    let why = "its agent asked you something since you agreed: Which color?";
    let kept = UpdateStep::Kept(why.to_owned());
    wait_for_update(&mut trial.client, "b", Some(&kept));
    assert_eq!(trial.names(), ["", "b"]);
}

#[test]
fn an_answer_on_its_way_to_its_agent_is_waited_for_by_a_set() {
    let mut trial = Conflicting::new(&["a", "b"], "#!/bin/sh\nexit 0\n");
    trial.merge(&["a"], &["b"]);
    assert_eq!(trial.merged().round, 0);
    trial.wait_until_asked("b", "in one merge commit");
    let session = trial.session("b");
    trial.resolve("b", "a\nb\n");
    let id = ask_from(&mut trial.client, &session, "Which color?");
    trial
        .client
        .expect_ok(ClientRequest::Questions(QuestionRequest::Answer {
            id,
            answers: vec![QueryAnswer {
                choice: Some(0),
                note: String::new(),
            }],
            to: Some(session.clone()),
        }));
    trial.end_turn("b");
    wait_for_question(&mut trial.client, id, &QuestionStep::Written);
    let update = trial.update("b");
    assert!(!matches!(update, Some(UpdateStep::Kept(_))), "{update:?}");
    assert_eq!(trial.names(), ["", "b"]);
    // It has its answer, and nothing to change for it.
    trial.turn(&session, AgentEventKind::TurnStarted, Status::Working);
    trial.end_turn("b");
    let merged = trial.merged();
    assert_eq!((merged.names, merged.round), (vec!["b".to_owned()], 1));
}

#[test]
fn a_set_waits_for_the_review_of_a_resolution_which_goes_back_once() {
    let mut trial = Conflicting::resolved_and_reviewed();
    // It is read apart from the change, and nothing goes meanwhile.
    let told = trial.reviewed("b", true);
    assert!(told.contains("git show --remerge-diff"), "{told}");
    assert!(told.contains("The files: notes."), "{told}");
    assert_eq!(trial.names(), ["", "b"]);
    trial.wait_until_asked("b", "how you resolved the conflicts with main");

    // Its agent corrects it in the merge commit, which is read once more.
    let session = trial.session("b");
    trial.turn(&session, AgentEventKind::TurnStarted, Status::Working);
    let path = trial.path("b");
    std::fs::write(path.join("notes"), "a\nb\n").expect("write a file");
    git(
        &path,
        &["commit", "--quiet", "--all", "--amend", "--no-edit"],
    );
    trial.ready("b", &session);
    trial.end_turn("b");
    assert_eq!(trial.names(), ["", "b"]);
    let told = trial.reviewed("b", false);
    assert!(told.contains("second and last review"), "{told}");
    let merged = trial.merged();
    assert_eq!((merged.names, merged.round), (vec!["b".to_owned()], 1));
    assert_eq!(merged.resolved, ["b: its agent resolved notes"]);
    let notes = std::fs::read_to_string(trial.app.join("notes")).expect("read it");
    assert_eq!(notes, "a\nb\n");
}

#[test]
fn a_resolution_that_its_agent_leaves_as_it_is_stops_there_for_the_user() {
    let mut trial = Conflicting::resolved_and_reviewed();
    trial.reviewed("b", true);
    trial.wait_until_asked("b", "how you resolved the conflicts with main");
    // Its agent ends its turn without saying that it is ready again.
    let session = trial.session("b");
    trial.turn(&session, AgentEventKind::TurnStarted, Status::Working);
    trial.end_turn("b");
    let why = "its reviewer found what blocks in how its agent resolved it";
    let kept = UpdateStep::Kept(why.to_owned());
    wait_for_update(&mut trial.client, "b", Some(&kept));
    assert_eq!(trial.names(), ["", "b"]);
}

#[test]
fn a_daemon_that_starts_asks_the_agents_of_a_set_that_were_not_asked_yet() {
    let mut trial = Conflicting::new(&["a", "b"], "#!/bin/sh\nexit 0\n");
    // Its agent is at work on something else: it is to be asked once it is
    // at rest.
    let b = trial.session("b");
    trial.turn(&b, AgentEventKind::TurnStarted, Status::Working);
    trial.merge(&["a"], &["b"]);
    assert_eq!(trial.merged().round, 0);

    trial.restart();
    trial.end_turn("b");
    trial.wait_until_asked("b", "in one merge commit");
    trial.resolve("b", "a\nb\n");
    trial.end_turn("b");
    let merged = trial.merged();
    // It went with its agent, which was asked once.
    assert_eq!(merged.left, Vec::<String>::new());
    assert_eq!(trial.names(), [""]);
    assert_eq!(trial.asked("b").matches("in one merge commit").count(), 1);
    assert_eq!((merged.names, merged.round), (vec!["b".to_owned()], 1));
}

#[test]
fn a_client_of_another_computer_runs_its_programs_with_what_this_one_has() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let shows = |client: &mut TestClient| {
        let session = client
            .try_create(CreateSession {
                program: "sh".to_owned(),
                args: vec![
                    "-c".to_owned(),
                    "printf '[%s]\\r\\n' \"$GYPAETE_FROM\"; cat".to_owned(),
                ],
                cwd: "/".to_owned(),
                env: vec![("GYPAETE_FROM".to_owned(), "the laptop".to_owned())],
                size: GridSize::new(40, 6),
                ..CreateSession::default()
            })
            .expect("the session starts");
        client.attach(&session.id);
        let mut screen = Snapshot::default();
        client.frames_until(&session.id, &mut screen, |screen| {
            screen.row_text(0).starts_with('[')
        });
        screen.row_text(0)
    };

    // The link says it first, and the environment of the other computer
    // is not the one programs run with here.
    let mut elsewhere = directory.client();
    elsewhere.send(ClientRequest::ComesFrom {
        computer: "laptop".to_owned(),
    });
    assert_eq!(shows(&mut elsewhere), "[]");

    // Said later, it is not taken: a client cannot say it of itself once it
    // has started to ask.
    let mut here = directory.client();
    assert_eq!(here.list().len(), 1);
    here.send(ClientRequest::ComesFrom {
        computer: "laptop".to_owned(),
    });
    assert_eq!(shows(&mut here), "[the laptop]");
}

/// What a reviewer says when nothing blocks, or when one point does.
fn verdict(blocking: bool) -> Verdict {
    Verdict {
        outcome: if blocking {
            Outcome::Blocking
        } else {
            Outcome::Clear
        },
        does: "The wheel scrolls the terminal.".to_owned(),
        asked: Asked::Yes,
        points: vec![Point {
            blocking,
            what: "It scrolls the wrong way.".to_owned(),
            details: "In scroll.rs.".to_owned(),
            ..Point::default()
        }],
        touches: vec!["what the user sees".to_owned()],
        ..Verdict::default()
    }
}

#[test]
fn each_merge_notes_whether_it_would_have_gone_without_the_user() {
    let directory = TestDir::new();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Someone"]);
    git(&app, &["config", "user.email", "someone@example.invalid"]);
    write_program(&app.join(".gypaete/check"), "#!/bin/sh\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "check"]);
    let agent = directory.fake_agent();
    let _daemon = directory.start();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    client.expect_ok(ClientRequest::Subscribe);
    // A worktree with a file, reviewed: nothing blocks. Its author.
    let reviewed = |client: &mut TestClient, name: &str, file: &str| {
        let author = client
            .try_create(CreateSession {
                program: agent.clone(),
                cwd: "/".to_owned(),
                size: GridSize::new(80, 8),
                worktree: Some(branch("app", name)),
                ..CreateSession::default()
            })
            .expect("the author starts");
        let path = directory.worktree("app", name);
        let file = path.join(file);
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("create it");
        std::fs::write(&file, "done\n").expect("write a file");
        git(&path, &["add", "."]);
        git(&path, &["commit", "--quiet", "--message", name]);
        let reply = client.request(ClientRequest::MarkReady {
            directory: text(&path),
            summary: String::new(),
            session: Some(author.id.clone()),
            answers: Vec::new(),
            card: Card::default(),
        });
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
        let added = client.event(
            |event| matches!(event, ServerEvent::SessionAdded(session) if session.is_reviewer()),
        );
        let ServerEvent::SessionAdded(reviewer) = added else {
            unreachable!()
        };
        let reply = client.request(ClientRequest::Reviewed {
            session: reviewer.id,
            verdict: verdict(false),
        });
        assert!(matches!(&reply, ServerReply::Note(_)), "{reply:?}");
        // It is kept on a thread of its own, after the answer.
        let deadline = Instant::now() + PATIENCE;
        loop {
            let worktrees = client.worktrees("app");
            let worktree = worktrees.iter().find(|worktree| worktree.name == name);
            let readiness = worktree.and_then(|worktree| worktree.readiness.as_ref());
            let review = readiness.and_then(|readiness| readiness.review.as_ref());
            if review.is_some_and(|review| review.step == ReviewStep::Over) {
                break;
            }
            assert!(Instant::now() < deadline, "{name} is not reviewed");
            thread::sleep(Duration::from_millis(5));
        }
        (author.id, git(&path, &["rev-parse", "HEAD"]))
    };
    let noted = || -> Vec<serde_json::Value> {
        let list = std::fs::read_to_string(directory.data_dir().join("dry-run.jsonl"));
        let list = list.expect("it was kept");
        list.lines()
            .map(|line| serde_json::from_str(line).expect("one merge a line"))
            .collect()
    };

    let base = git(&app, &["rev-parse", "HEAD"]);
    let (guide_author, guide) = reviewed(&mut client, "guide", "docs/guide.md");
    let (code_author, code) = reviewed(&mut client, "code", "src/main.rs");
    let candidate = |name: &str, head: &str| Candidate {
        name: name.to_owned(),
        head: head.to_owned(),
    };
    client.expect_ok(ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Merge(MergeTogether {
            worktrees: vec![candidate("guide", &guide), candidate("code", &code)],
            close: vec![guide_author, code_author],
            ..MergeTogether::default()
        }),
    });
    let merged = client.event(|event| matches!(event, ServerEvent::MergedTogether(_)));
    let ServerEvent::MergedTogether(merged) = merged else {
        unreachable!()
    };
    assert_eq!(merged.names, ["guide", "code"]);
    assert_eq!(merged.would_go, ["guide"]);
    let list = noted();
    let of = |at: usize, key: &str| list[at][key].clone();
    assert_eq!(list.len(), 2);
    assert_eq!(of(0, "worktree"), "guide");
    assert_eq!(of(0, "head"), guide.as_str());
    assert_eq!(of(0, "base"), base.as_str());
    assert_eq!(of(0, "would_go"), true);
    assert_eq!(of(0, "checked"), true);
    assert_eq!(of(1, "would_go"), false);
    let why = of(1, "why_not").to_string();
    assert!(why.contains("src/main.rs"), "{why}");

    // One that is merged by itself, without the check.
    let (author, head) = reviewed(&mut client, "more", "docs/more.md");
    client.expect_ok(ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "more".to_owned(),
        head,
        close: vec![author],
        delete_branch: false,
    });
    let list = noted();
    assert_eq!(list.len(), 3);
    assert_eq!(list[2]["would_go"], true);
    assert_eq!(list[2]["checked"], false);
}

#[test]
fn work_that_is_ready_is_reviewed_by_an_agent_that_did_not_write_it() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    std::fs::create_dir_all(app.join(".gypaete")).expect("create");
    std::fs::write(app.join(".gypaete/review"), "Every change has a test.\n").expect("write");
    let author = client
        .try_create(CreateSession {
            program: agent.clone(),
            cwd: "/".to_owned(),
            size: GridSize::new(120, 30),
            worktree: Some(branch("app", "fix")),
            ..CreateSession::default()
        })
        .expect("the author starts");
    assert_eq!(author.agent, "claude");
    let fix = directory.worktree("app", "fix");
    client.expect_ok(ClientRequest::Subscribe);
    // What its user asks is kept for its reviewer, and the host is not told.
    let asked = AgentEvent::new(AgentEventKind::TurnStarted).prompt("Make the wheel scroll.");
    client.report(&author.id, asked);
    client.report(&author.id, AgentEvent::new(AgentEventKind::TurnEnded));

    std::fs::write(fix.join("wheel"), "scrolls\n").expect("write a file");
    git(&fix, &["add", "wheel"]);
    git(
        &fix,
        &["commit", "--quiet", "--message", "Scroll with the wheel"],
    );
    let ready = |client: &mut TestClient, session: &SessionId, answers| {
        client.request(ClientRequest::MarkReady {
            directory: text(&fix),
            summary: "the wheel scrolls".to_owned(),
            session: Some(session.clone()),
            answers,
            card: Card::default(),
        })
    };
    let reply = ready(&mut client, &author.id, Vec::new());
    let ServerReply::Comparison(comparison) = reply else {
        panic!("{reply:?}");
    };
    assert_eq!(comparison.review, 1);

    // The reviewer is a tab of the worktree, which reads and does not write.
    let added = client.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    let ServerEvent::SessionAdded(reviewer) = added else {
        unreachable!()
    };
    assert_eq!(reviewer.name, "Reviewer");
    assert_eq!(reviewer.agent, "claude");
    assert_eq!(reviewer.program, agent);
    assert_eq!(reviewer.worktree, "fix");
    let args = reviewer.args.join(" ");
    for wanted in [
        "--permission-mode dontAsk",
        "--disallowedTools Edit Write NotebookEdit",
        "--model opus",
        "--effort high",
        "Make the wheel scroll.",
        "the wheel scrolls",
        "Scroll with the wheel",
        "Every change has a test.",
    ] {
        assert!(args.contains(wanted), "{wanted:?} in {args}");
    }
    let review = |client: &mut TestClient| {
        let worktrees = client.worktrees("app");
        let readiness = worktrees[1].readiness.clone().expect("it is ready");
        readiness.review.expect("it is reviewed")
    };
    assert_eq!(review(&mut client).step, ReviewStep::Running);
    let sessions = client.list();
    let of = |id: &SessionId| sessions.iter().find(|session| session.id == *id).cloned();
    let reviewer = of(&reviewer.id).expect("listed");
    assert_eq!(reviewer.review, Some(SessionReview::Reviewer));
    let news = of(&author.id).and_then(|author| author.review_news().cloned());
    assert!(news.is_some_and(|news| !news.over));

    // It is not the agent of its worktree.
    let refusal = client.expect_error(ClientRequest::MarkReady {
        directory: text(&fix),
        summary: String::new(),
        session: Some(reviewer.id.clone()),
        answers: Vec::new(),
        card: Card::default(),
    });
    assert!(
        refusal.message.contains("gypaete reviewed"),
        "{}",
        refusal.message
    );
    // And only it says what it found.
    let refusal = client.expect_error(ClientRequest::Reviewed {
        session: author.id.clone(),
        verdict: verdict(false),
    });
    assert!(
        refusal.message.contains("reviews nothing"),
        "{}",
        refusal.message
    );

    let reply = client.request(ClientRequest::Reviewed {
        session: reviewer.id.clone(),
        verdict: verdict(false),
    });
    assert!(
        matches!(&reply, ServerReply::Note(note) if note.starts_with("Taken.")),
        "{reply:?}"
    );
    let over = review(&mut client);
    assert_eq!(over.step, ReviewStep::Over);
    assert_eq!(over.in_words(), "reviewed · nothing blocks");
    assert_eq!(
        over.verdict
            .as_ref()
            .map(|verdict| verdict.points[0].number),
        Some(1)
    );
    // Once.
    let refusal = client.expect_error(ClientRequest::Reviewed {
        session: reviewer.id.clone(),
        verdict: verdict(true),
    });
    assert!(
        refusal.message.contains("taken already"),
        "{}",
        refusal.message
    );

    // Said again with nothing changed: what was found holds, and nobody
    // reads it again.
    let reply = ready(&mut client, &author.id, Vec::new());
    assert!(
        matches!(&reply, ServerReply::Comparison(comparison) if comparison.review == 0),
        "{reply:?}"
    );
    assert_eq!(review(&mut client), over);
    assert_eq!(client.list().len(), 2);

    // Changed: a second review, by another reviewer. The one before is
    // closed.
    std::fs::write(fix.join("wheel"), "scrolls both ways\n").expect("write a file");
    git(
        &fix,
        &["commit", "--quiet", "--all", "--message", "Both ways"],
    );
    let reply = ready(&mut client, &author.id, Vec::new());
    assert!(
        matches!(&reply, ServerReply::Comparison(comparison) if comparison.review == 2),
        "{reply:?}"
    );
    client.event(|event| matches!(event, ServerEvent::SessionRemoved(id) if *id == reviewer.id));
    let added = client.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    let ServerEvent::SessionAdded(second) = added else {
        unreachable!()
    };
    let args = second.args.join(" ");
    assert!(args.contains("It scrolls the wrong way."), "{args}");
    assert!(args.contains("Both ways"), "{args}");

    // A reviewer that changes the worktree reviewed nothing.
    std::fs::write(fix.join("wheel"), "changed\n").expect("write a file");
    let reply = client.request(ClientRequest::Reviewed {
        session: second.id.clone(),
        verdict: verdict(true),
    });
    assert!(
        matches!(&reply, ServerReply::Note(note) if note.starts_with("Not taken")),
        "{reply:?}"
    );
    git(&fix, &["checkout", "--quiet", "--", "wheel"]);
    let void = review(&mut client);
    assert!(matches!(void.step, ReviewStep::Void(_)), "{void:?}");
    assert_eq!(void.verdict, None);
}

#[test]
fn a_reviewer_that_ends_without_a_verdict_reviewed_nothing_and_a_repository_can_do_without() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let author = client
        .try_create(CreateSession {
            program: agent,
            cwd: "/".to_owned(),
            size: GridSize::new(120, 30),
            worktree: Some(branch("app", "fix")),
            ..CreateSession::default()
        })
        .expect("the author starts");
    let fix = directory.worktree("app", "fix");
    client.expect_ok(ClientRequest::Subscribe);
    std::fs::write(fix.join("wheel"), "scrolls\n").expect("write a file");
    git(&fix, &["add", "wheel"]);
    git(&fix, &["commit", "--quiet", "--message", "Scroll"]);
    let ready = |client: &mut TestClient| {
        client.request(ClientRequest::MarkReady {
            directory: text(&fix),
            summary: String::new(),
            session: Some(author.id.clone()),
            answers: Vec::new(),
            card: Card::default(),
        })
    };
    ready(&mut client);
    let added = client.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    let ServerEvent::SessionAdded(reviewer) = added else {
        unreachable!()
    };
    client.report(&reviewer.id, AgentEvent::new(AgentEventKind::TurnStarted));
    client.report(&reviewer.id, AgentEvent::new(AgentEventKind::TurnEnded));
    let review = |client: &mut TestClient| {
        let worktrees = client.worktrees("app");
        worktrees[1]
            .readiness
            .clone()
            .and_then(|readiness| readiness.review)
    };
    // It is kept on a thread of its own, which then says so.
    let deadline = Instant::now() + PATIENCE;
    while review(&mut client).is_some_and(|review| review.step == ReviewStep::Running) {
        assert!(Instant::now() < deadline, "the review still runs");
        client.event(|event| matches!(event, ServerEvent::WorktreesChanged));
    }
    let step = review(&mut client).map(|review| review.step);
    assert_eq!(
        step,
        Some(ReviewStep::Void(
            "its reviewer ended its turn without saying what it found".to_owned()
        ))
    );

    // Turned off, there is none.
    client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    assert!(!client.repositories()[0].review);
    assert!(
        client
            .worktrees("app")
            .iter()
            .all(|worktree| !worktree.reviewed)
    );
    let reply = ready(&mut client);
    assert!(
        matches!(&reply, ServerReply::Comparison(comparison) if comparison.review == 0),
        "{reply:?}"
    );
    assert_eq!(review(&mut client), None);
}

#[test]
fn what_blocks_goes_back_to_its_author_and_the_review_is_over_once_it_answered() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    let author = client
        .try_create(CreateSession {
            program: claude,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", "fix")),
            ..CreateSession::default()
        })
        .expect("the author starts");
    let fix = directory.worktree("app", "fix");
    client.expect_ok(ClientRequest::Subscribe);
    client.report(&author.id, AgentEvent::new(AgentEventKind::Started));
    client.status(&author.id, Status::Idle);
    std::fs::write(fix.join("wheel"), "scrolls\n").expect("write a file");
    git(&fix, &["add", "wheel"]);
    git(&fix, &["commit", "--quiet", "--message", "Scroll"]);
    let reply = client.request(ClientRequest::MarkReady {
        directory: text(&fix),
        summary: String::new(),
        session: Some(author.id.clone()),
        answers: Vec::new(),
        card: Card::default(),
    });
    assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    let added = client.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    let ServerEvent::SessionAdded(reviewer) = added else {
        unreachable!()
    };
    let reply = client.request(ClientRequest::Reviewed {
        session: reviewer.id.clone(),
        verdict: verdict(true),
    });
    assert!(
        matches!(&reply, ServerReply::Note(note) if note.contains("go to its author")),
        "{reply:?}"
    );
    // Written to its author, which is at rest, and the user is not told
    // yet.
    let asked = || std::fs::read_to_string(fix.with_extension("asked")).unwrap_or_default();
    let deadline = Instant::now() + PATIENCE;
    while !asked().contains("It scrolls the wrong way.") {
        assert!(
            Instant::now() < deadline,
            "its author was not told: {:?}",
            asked()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(asked().contains("--answer <number>"), "{}", asked());
    let news = |client: &mut TestClient| {
        let sessions = client.list();
        let author = sessions.iter().find(|session| session.id == author.id);
        author.and_then(|author| author.review_news().cloned())
    };
    assert!(news(&mut client).is_some_and(|news| !news.over));
    // It takes it, and ends without saying the work is ready again: what
    // it did not correct is left to the user.
    client.report(&author.id, AgentEvent::new(AgentEventKind::TurnStarted));
    client.report(&author.id, AgentEvent::new(AgentEventKind::TurnEnded));
    let news = news(&mut client).expect("it has news of the review");
    assert!(news.over);
    assert_eq!(news.words, "reviewed · 1 point open");

    // The user merges all the same. Its reviewer, which still runs, goes
    // with it without being named, and holds nothing back.
    assert!(
        client
            .list()
            .iter()
            .any(|session| session.id == reviewer.id)
    );
    client.expect_ok(ClientRequest::MergeWorktree {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        head: git(&fix, &["rev-parse", "HEAD"]),
        close: vec![author.id.clone()],
        delete_branch: false,
    });
    assert!(!fix.exists());
    assert!(client.list().is_empty());
}

#[test]
fn the_window_is_drawn_before_and_after_a_change_that_is_ready_and_compared() {
    use gypaete_proto::{ChangedScene, PicturesStep, ReadPicture};
    use image::{Rgba, RgbaImage};

    let picture = |path: &Path, dot: Option<(u32, u32)>| {
        let mut picture = RgbaImage::from_pixel(10, 8, Rgba([250, 250, 250, 255]));
        if let Some((x, y)) = dot {
            picture.put_pixel(x, y, Rgba([120, 20, 40, 255]));
        }
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("make it");
        picture.save(path).expect("save it");
    };
    let directory = TestDir::new();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Someone"]);
    git(&app, &["config", "user.email", "someone@example.invalid"]);
    let out = directory.0.path().join("out");
    std::fs::create_dir_all(&out).expect("create a directory");
    // It draws by copying its scenes, and says where it was run.
    let script = format!(
        "#!/bin/sh\npwd >> {}/drawn\ncp scenes/*.png \"$1\"/\n",
        out.display()
    );
    write_program(&app.join(".gypaete/pictures"), &script);
    std::fs::write(
        app.join(".gypaete/pictures-from"),
        "# The window\nscenes/\n",
    )
    .expect("write a file");
    picture(&app.join("scenes/list.png"), None);
    picture(&app.join("scenes/merge.png"), None);
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "pictures"]);
    let daemon = directory.start();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    client.expect_ok(ClientRequest::Subscribe);
    let make = |client: &mut TestClient, name: &str, change: &dyn Fn(&Path)| {
        let session = client
            .create_in_worktree(branch("app", name), "exec cat")
            .expect("the session starts");
        let path = directory.worktree("app", name);
        change(&path);
        git(&path, &["add", "."]);
        git(&path, &["commit", "--quiet", "--message", name]);
        let mark = ClientRequest::MarkReady {
            directory: text(&path),
            summary: "it works".to_owned(),
            session: None,
            answers: Vec::new(),
            card: Card::default(),
        };
        assert!(matches!(client.request(mark), ServerReply::Comparison(_)));
        client.expect_ok(ClientRequest::CloseSession(session.id));
    };
    make(&mut client, "words", &|path| {
        std::fs::write(path.join("README"), "other words\n").expect("write a file");
    });
    make(&mut client, "look", &|path| {
        picture(&path.join("scenes/merge.png"), Some((7, 3)));
        picture(&path.join("scenes/new.png"), None);
    });
    // It is drawn without being asked: nothing listed the worktrees yet.
    let drawn = || std::fs::read_to_string(out.join("drawn")).unwrap_or_default();
    while drawn().lines().count() < 2 {
        client.event(|event| *event == ServerEvent::WorktreesChanged);
    }
    let pictures_of = |client: &mut TestClient, name: &str| {
        let worktrees = client.worktrees("app");
        let worktree = worktrees.iter().find(|worktree| worktree.name == name);
        let readiness = worktree.and_then(|worktree| worktree.readiness.clone());
        readiness
            .expect("it is ready")
            .pictures
            .expect("it is drawn")
    };
    // What changes nothing the window is drawn from is not drawn.
    assert_eq!(
        pictures_of(&mut client, "words").step,
        PicturesStep::SameCode
    );
    let compared = loop {
        let pictures = pictures_of(&mut client, "look");
        match &pictures.step {
            PicturesStep::Compared => break pictures,
            PicturesStep::Waiting | PicturesStep::Drawing => {}
            other => panic!("it is not drawn: {other:?}"),
        }
        client.event(|event| *event == ServerEvent::WorktreesChanged);
    };
    assert_eq!(compared.scenes, 3);
    assert_eq!(
        compared.changed,
        [ChangedScene {
            name: "merge".to_owned(),
            x: 7,
            y: 3,
            width: 1,
            height: 1,
        }]
    );
    assert_eq!(compared.added, ["new"]);
    assert!(compared.gone.is_empty());
    // Main was drawn in a folder of its own, the worktree in itself.
    let drawn = std::fs::read_to_string(out.join("drawn")).expect("it was drawn");
    let drawn: Vec<&str> = drawn.lines().collect();
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert!(drawn[0].ends_with("/main"), "{drawn:?}");
    assert_eq!(Path::new(drawn[1]), directory.worktree("app", "look"));
    // A picture is read as it was drawn.
    let read = |client: &mut TestClient, kept: &str, scene: &str| {
        client.request(ClientRequest::ReadPicture(ReadPicture {
            repository: "app".to_owned(),
            kept: kept.to_owned(),
            scene: scene.to_owned(),
        }))
    };
    let ServerReply::Picture(png) = read(&mut client, &compared.after, "merge") else {
        panic!("expected a picture");
    };
    let written =
        std::fs::read(directory.worktree("app", "look").join("scenes/merge.png")).expect("read it");
    assert_eq!(png, written);
    assert!(matches!(
        read(&mut client, "..", "merge"),
        ServerReply::Error(_)
    ));
    // Listed again, it is not drawn again.
    pictures_of(&mut client, "look");
    let again = std::fs::read_to_string(out.join("drawn")).expect("it was drawn");
    assert_eq!(again.lines().count(), 2);
    drop(daemon);
}

#[test]
fn what_the_user_agreed_to_ahead_is_merged_once_its_review_ends_well() {
    let directory = TestDir::new();
    let app = directory.repository("app");
    git(&app, &["config", "user.name", "Someone"]);
    git(&app, &["config", "user.email", "someone@example.invalid"]);
    write_program(&app.join(".gypaete/check"), "#!/bin/sh\nexit 0\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "check"]);
    let _daemon = directory.start();
    let agent = directory.fake_agent();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    client.expect_ok(ClientRequest::Subscribe);
    let together = |request| ClientRequest::Together {
        repository: "app".to_owned(),
        request,
    };
    let review = |client: &mut TestClient, name: &str| {
        let worktrees = client.worktrees("app");
        let worktree = worktrees.iter().find(|worktree| worktree.name == name);
        let readiness = worktree.and_then(|worktree| worktree.readiness.clone());
        readiness.and_then(|readiness| readiness.review)
    };
    // It is kept on a thread of its own, after the answer.
    let agreed_to = |client: &mut TestClient, name: &str| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let once = review(client, name).expect("it is reviewed").once_reviewed;
            if !once.is_empty() || Instant::now() > deadline {
                return once;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let not_agreed_to = |client: &mut TestClient, name: &str| {
        let deadline = Instant::now() + PATIENCE;
        while !review(client, name)
            .expect("it is reviewed")
            .once_reviewed
            .is_empty()
        {
            assert!(Instant::now() < deadline, "{name} is still agreed to");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // A worktree with a commit, said to be ready, and its reviewer.
    let ready = |client: &mut TestClient, name: &str| {
        let author = client
            .try_create(CreateSession {
                program: agent.clone(),
                cwd: "/".to_owned(),
                size: GridSize::new(80, 8),
                worktree: Some(branch("app", name)),
                ..CreateSession::default()
            })
            .expect("the author starts");
        let path = directory.worktree("app", name);
        std::fs::write(path.join(name), "done\n").expect("write a file");
        git(&path, &["add", name]);
        git(&path, &["commit", "--quiet", "--message", name]);
        let reply = client.request(ClientRequest::MarkReady {
            directory: text(&path),
            summary: String::new(),
            session: Some(author.id.clone()),
            answers: Vec::new(),
            card: Card::default(),
        });
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
        let added = client.event(
            |event| matches!(event, ServerEvent::SessionAdded(session) if session.is_reviewer()),
        );
        let ServerEvent::SessionAdded(reviewer) = added else {
            unreachable!()
        };
        let head = git(&path, &["rev-parse", "HEAD"]);
        (
            reviewer.id,
            Candidate {
                name: name.to_owned(),
                head,
            },
        )
    };

    // Only for the commit that is being reviewed.
    let (reviewer, late) = ready(&mut client, "late");
    let refusal = client.expect_error(together(TogetherRequest::OnceReviewed {
        worktree: Candidate {
            name: "late".to_owned(),
            head: "0000".to_owned(),
        },
        start: start(),
    }));
    assert_eq!(refusal.code, ErrorCode::NotFound, "{}", refusal.message);
    // Nor where it could not go through the check.
    let check = app.join(".gypaete/check");
    let mode = |mode| {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&check, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    mode(0o644);
    let refusal = client.expect_error(together(TogetherRequest::OnceReviewed {
        worktree: late.clone(),
        start: start(),
    }));
    assert!(
        refusal.message.contains("not executable"),
        "{}",
        refusal.message
    );
    mode(0o755);
    client.expect_ok(together(TogetherRequest::OnceReviewed {
        worktree: late.clone(),
        start: start(),
    }));
    assert_eq!(agreed_to(&mut client, "late"), late.head);
    // Taken back, and given again.
    client.expect_ok(together(TogetherRequest::NotOnceReviewed(late.clone())));
    not_agreed_to(&mut client, "late");
    client.expect_ok(together(TogetherRequest::OnceReviewed {
        worktree: late.clone(),
        start: start(),
    }));
    assert_eq!(agreed_to(&mut client, "late"), late.head);

    // What blocks spends the agreement, and nothing is merged.
    let reply = client.request(ClientRequest::Reviewed {
        session: reviewer,
        verdict: verdict(true),
    });
    assert!(matches!(&reply, ServerReply::Note(_)), "{reply:?}");
    not_agreed_to(&mut client, "late");
    assert!(directory.worktree("app", "late").is_dir());
    // Over, it is merged as any other.
    let refusal = client.expect_error(together(TogetherRequest::OnceReviewed {
        worktree: late,
        start: start(),
    }));
    assert!(refusal.message.contains("merge it"), "{}", refusal.message);

    // Nor is one merged by itself that asks something: neither agreed to, nor
    // merged when it asks after they agreed.
    let (reviewer, asks) = ready(&mut client, "asks");
    let author = (client.list().into_iter())
        .find(|session| session.worktree == "asks" && !session.is_reviewer())
        .expect("its author is there")
        .id;
    let once = || {
        together(TogetherRequest::OnceReviewed {
            worktree: asks.clone(),
            start: start(),
        })
    };
    let first = ask_from(&mut client, &author, "Which color?");
    let refusal = client.expect_error(once());
    assert!(
        refusal.message.contains("asks you something"),
        "{}",
        refusal.message
    );
    client.expect_ok(ClientRequest::Questions(QuestionRequest::Change {
        id: first,
        change: QuestionChange::PutAway,
    }));
    client.expect_ok(once());
    ask_from(&mut client, &author, "Which size?");
    let reply = client.request(ClientRequest::Reviewed {
        session: reviewer,
        verdict: verdict(false),
    });
    assert!(matches!(&reply, ServerReply::Note(_)), "{reply:?}");
    not_agreed_to(&mut client, "asks");
    assert!(directory.worktree("app", "asks").is_dir());

    // A review that ends well merges it, through the check.
    let (reviewer, fix) = ready(&mut client, "fix");
    client.expect_ok(together(TogetherRequest::OnceReviewed {
        worktree: fix.clone(),
        start: start(),
    }));
    let reply = client.request(ClientRequest::Reviewed {
        session: reviewer,
        verdict: verdict(false),
    });
    assert!(matches!(&reply, ServerReply::Note(_)), "{reply:?}");
    let merged = client.event(|event| matches!(event, ServerEvent::MergedTogether(_)));
    let ServerEvent::MergedTogether(merged) = merged else {
        unreachable!()
    };
    assert_eq!(merged.names, vec!["fix".to_owned()]);
    assert!(app.join("fix").is_file());
    assert!(!app.join("late").exists() && !app.join("asks").exists());
}

/// What stands in for `gh`: what GitHub would answer is in files beside it,
/// and it adds what it is asked to another. A pull request that is opened is
/// there from then on.
const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" | head -n 1 >>"$here/asked"
[ -e "$here/refuses" ] && { cat "$here/refuses" >&2; exit 1; }
case "$1 $2" in
"pr list") cat "$here/list" ;;
"pr checks") cat "$here/checks" ;;
"repo view") cat "$here/repository" ;;
"pr merge")
    # As GitHub does it: a merge commit, there.
    hub="git --git-dir=$here/../hub.git"
    fix=$($hub rev-parse fix)
    [ "$5" = "--match-head-commit=$fix" ] || exit 1
    tree=$($hub merge-tree --write-tree main fix)
    merged=$(GIT_AUTHOR_NAME=a GIT_AUTHOR_EMAIL=a GIT_COMMITTER_NAME=a GIT_COMMITTER_EMAIL=a \
        $hub commit-tree "$tree" -p main -p fix -m merged)
    $hub update-ref refs/heads/main "$merged"
    echo "[{\"number\":7,\"state\":\"MERGED\",\"headRefOid\":\"$fix\",\"baseRefName\":\"main\"}]" >"$here/list"
    ;;
"pr create")
    cat >"$here/text"
    [ -e "$here/cannot-open" ] && { cat "$here/cannot-open" >&2; exit 1; }
    head=$(git rev-parse fix)
    echo "[{\"number\":7,\"state\":\"OPEN\",\"title\":\"One\",\"headRefOid\":\"$head\",
        \"baseRefName\":\"main\",\"statusCheckRollup\":[{}]}]" >"$here/list"
    echo https://github.com/someone/app/pull/7
    ;;
"run view") printf 'tests\tRun\t2026-12-10T15:46:59.1317675Z it broke\n' ;;
"api graphql") cat "$here/said" ;;
*) exit 64 ;;
esac
"#;

/// A repository `app` that is shared, with a worktree `fix` that has a commit
/// of its own, and a stand-in for GitHub.
struct Shared {
    directory: TestDir,
    _daemon: Daemon,
    client: TestClient,
    app: PathBuf,
    fix: PathBuf,
}

impl Shared {
    fn new() -> Self {
        let directory = TestDir::new();
        let daemon = directory.start();
        let app = directory.repository("app");
        let mut client = directory.client();
        client.add_repository(&app, "").expect("it is added");
        client.expect_ok(ClientRequest::Subscribe);
        let hub = text(&directory.0.path().join("hub.git"));
        git(&app, &["init", "--quiet", "--bare", &hub]);
        git(&app, &["remote", "add", "origin", &hub]);
        git(&app, &["push", "--quiet", "origin", "main"]);
        client
            .create_in_worktree(branch("app", "fix"), "cat")
            .expect("its worktree is made");
        let fix = directory.worktree("app", "fix");
        git(&fix, &["commit", "--quiet", "--allow-empty", "-m", "fix"]);
        let shared = Self {
            directory,
            _daemon: daemon,
            client,
            app,
            fix,
        };
        shared.github("list", "[]");
        shared.github(
            "repository",
            r#"{"nameWithOwner":"someone/app","visibility":"PUBLIC","mergeCommitAllowed":true}"#,
        );
        shared.github(
            "checks",
            r#"[{"name":"tests","workflow":"CI","bucket":"fail",
                "link":"https://github.com/someone/app/actions/runs/1/job/23"},
                {"name":"site","bucket":"pending","link":"https://example.org"}]"#,
        );
        shared
    }

    /// Installs the stand-in, which was missing until then.
    fn install(&self) {
        write_program(&self.directory.fake_gh(), FAKE_GH);
    }

    fn beside(&self, file: &str) -> PathBuf {
        self.directory.fake_gh().with_file_name(file)
    }

    /// Has GitHub answer this.
    fn github(&self, file: &str, answer: &str) {
        let path = self.beside(file);
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create it");
        std::fs::write(path, answer).expect("write the answer");
    }

    /// What GitHub was asked since the last time.
    fn was_asked(&self) -> Vec<String> {
        let asked = std::fs::read_to_string(self.beside("asked")).unwrap_or_default();
        let _ = std::fs::remove_file(self.beside("asked"));
        let words = |line: &str| line.split(' ').take(2).collect::<Vec<_>>().join(" ");
        asked.lines().map(words).collect()
    }

    fn ask(&self, request: PullRequestRequest) -> ClientRequest {
        ClientRequest::PullRequest {
            repository: "app".to_owned(),
            name: "fix".to_owned(),
            request,
        }
    }

    fn open(&self, title: &str) -> ClientRequest {
        self.ask(PullRequestRequest::Open(OpenPullRequest {
            head: git(&self.fix, &["rev-parse", "HEAD"]),
            title: title.to_owned(),
            text: "What it does.".to_owned(),
            draft: false,
        }))
    }

    /// The commit that the branch has on the remote.
    fn pushed(&self) -> String {
        let there = git(&self.app, &["ls-remote", "origin", "refs/heads/fix"]);
        there.split('\t').next().unwrap_or_default().to_owned()
    }

    fn listed(&mut self) -> Option<PullRequest> {
        let worktrees = self.client.worktrees("app");
        worktrees[1].pull_request.clone()
    }
}

#[test]
fn a_pull_request_is_opened_for_a_worktree_and_followed() {
    let mut shared = Shared::new();
    let news = |event: &ServerEvent| *event == ServerEvent::WorktreesChanged;

    // Without `gh` nothing is sent, and what to do is said.
    let refused = shared.client.expect_error(shared.open("One"));
    assert!(
        refused.message.contains("https://cli.github.com"),
        "{refused:?}"
    );
    assert_eq!(shared.pushed(), "");
    shared.install();
    shared.github("refuses", "HTTP 401: Bad credentials\n");
    let refused = shared.client.expect_error(shared.open("One"));
    assert!(refused.message.contains("gh auth login"), "{refused:?}");
    assert_eq!(shared.pushed(), "");
    std::fs::remove_file(shared.beside("refuses")).expect("it answers again");
    let read = shared.ask(PullRequestRequest::Read);
    assert_eq!(
        shared.client.request(read.clone()),
        ServerReply::PullRequest(None)
    );
    shared.was_asked();

    // What was not agreed to is not sent either.
    let refused = shared.client.expect_error(shared.open(" "));
    assert_eq!(refused.code, ErrorCode::Invalid);
    let other = shared.ask(PullRequestRequest::Open(OpenPullRequest {
        head: "16e6af1".to_owned(),
        title: "One".to_owned(),
        ..OpenPullRequest::default()
    }));
    let refused = shared.client.expect_error(other);
    assert!(refused.message.contains("another commit"), "{refused:?}");
    assert_eq!(
        (shared.pushed(), shared.was_asked()),
        (String::new(), vec![])
    );

    let head = git(&shared.fix, &["rev-parse", "HEAD"]);
    let opened = PullRequest {
        number: 7,
        title: "One".to_owned(),
        state: PullRequestState::Open,
        head: head.clone(),
        base: "main".to_owned(),
        decision: Approval::None,
        checks: vec![
            Check {
                name: "tests".to_owned(),
                workflow: "CI".to_owned(),
                outcome: CheckOutcome::Failed,
                url: "https://github.com/someone/app/actions/runs/1/job/23".to_owned(),
                job: "23".to_owned(),
            },
            Check {
                name: "site".to_owned(),
                outcome: CheckOutcome::Running,
                url: "https://example.org".to_owned(),
                ..Check::default()
            },
        ],
        ..PullRequest::default()
    };
    let reply = shared.client.request(shared.open("One"));
    assert_eq!(
        reply,
        ServerReply::PullRequest(Some(Box::new(opened.clone())))
    );
    assert_eq!(shared.pushed(), head);
    let text = std::fs::read_to_string(shared.beside("text")).expect("its text");
    assert_eq!(text, "What it does.\n");
    shared.client.event(news);
    assert_eq!(shared.listed(), Some(opened));
    // Listing asks nobody.
    shared.was_asked();
    shared.listed();
    assert!(shared.was_asked().is_empty());
    let refused = shared.client.expect_error(shared.open("Two"));
    assert!(refused.message.contains("already"), "{refused:?}");
    assert_eq!(shared.was_asked(), ["pr list"]);

    // It is told when it changed, and only then.
    shared.client.events.clear();
    shared.client.request(read.clone());
    assert!(!shared.client.events.iter().any(news));
    let merged = format!(r#"[{{"number":7,"state":"MERGED","headRefOid":"{head}"}}]"#);
    shared.github("list", &merged);
    shared.client.request(read.clone());
    shared.client.event(news);
    let known = shared.listed().expect("it is known");
    assert_eq!(known.state, PullRequestState::Merged);
    assert!(known.checks.is_empty());

    // The one of somebody else, whose branch has the same name.
    shared.github(
        "list",
        r#"[{"number":9,"state":"OPEN","headRefOid":"c3","isCrossRepository":true}]"#,
    );
    assert_eq!(shared.client.request(read), ServerReply::PullRequest(None));
    assert_eq!(shared.listed(), None);
    let main = ClientRequest::PullRequest {
        repository: "app".to_owned(),
        name: String::new(),
        request: PullRequestRequest::Read,
    };
    assert_eq!(shared.client.expect_error(main).code, ErrorCode::Invalid);
}

#[test]
fn what_failed_and_what_people_say_goes_to_the_agent_of_the_worktree() {
    let mut shared = Shared::new();
    shared.install();
    shared.client.request(shared.open("One"));
    shared.github(
        "said",
        r#"{"data":{"repository":{"pullRequest":{
            "comments":{"nodes":[{"id":"C1","body":"Nice.","author":{"login":"bob"}}]},
            "reviewThreads":{"nodes":[{"id":"T1","path":"README","line":1,"comments":{"nodes":[
                {"body":"Why?","author":{"login":"ada"},"authorAssociation":"OWNER"}]}}]}}}}}"#,
    );
    let job = || "23".to_owned();
    let log = shared.ask(PullRequestRequest::ReadLog { job: job() });
    let ServerReply::CheckLog(log) = shared.client.request(log) else {
        panic!("no log");
    };
    assert_eq!((log.text.as_str(), log.cut), ("it broke", false));
    let nothing = shared.ask(PullRequestRequest::ReadLog { job: String::new() });
    assert_eq!(shared.client.expect_error(nothing).code, ErrorCode::Invalid);
    let said = shared.ask(PullRequestRequest::ReadDiscussions);
    let ServerReply::Discussions(said) = shared.client.request(said) else {
        panic!("nothing is said");
    };
    let ids: Vec<&str> = said.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["C1", "T1"]);
    // Whoever asks first tells the others what changed.
    shared.client.events.clear();
    let list = std::fs::read_to_string(shared.beside("list")).expect("the list");
    shared.github("list", &list.replace("\"One\"", "\"Two\""));
    let again = shared.ask(PullRequestRequest::ReadDiscussions);
    shared.client.request(again);
    shared
        .client
        .event(|event| *event == ServerEvent::WorktreesChanged);
    assert_eq!(shared.listed().expect("it is known").title, "Two");

    // A shell is there, and no agent.
    let failure = shared.ask(PullRequestRequest::TellCheck { job: job() });
    let refused = shared.client.expect_error(failure.clone());
    assert!(refused.message.contains("no agent in fix"), "{refused:?}");

    let claude = text(&write_program(
        &shared.directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    let agent = shared.client.try_create(CreateSession {
        program: claude,
        env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
        cwd: "/".to_owned(),
        size: GridSize::new(80, 8),
        worktree: Some(branch("app", "fix")),
        ..CreateSession::default()
    });
    let agent = agent.expect("the agent starts").id;
    shared
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnStarted));
    shared.client.status(&agent, Status::Working);
    let file = shared.fix.with_file_name("fix.asked");
    let asked = || std::fs::read_to_string(&file).unwrap_or_default();

    // It waits for the agent to be at rest. Sent twice, it is told once.
    shared.client.expect_ok(failure.clone());
    shared.client.expect_ok(failure);
    let gone = shared.ask(PullRequestRequest::TellCheck {
        job: "24".to_owned(),
    });
    assert_eq!(shared.client.expect_error(gone).code, ErrorCode::NotFound);
    let gone = shared.ask(PullRequestRequest::TellDiscussions {
        ids: vec!["T1".to_owned(), "T2".to_owned()],
    });
    assert_eq!(shared.client.expect_error(gone).code, ErrorCode::NotFound);
    let remark = shared.ask(PullRequestRequest::TellDiscussions {
        ids: vec!["T1".to_owned()],
    });
    shared.client.expect_ok(remark);
    assert_eq!(asked(), "");

    let deadline = Instant::now() + PATIENCE;
    let wait_for = |what: &str| {
        while !asked().contains(what) {
            assert!(Instant::now() < deadline, "it was not told: {:?}", asked());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let ended = || AgentEvent::new(AgentEventKind::TurnEnded);
    shared.client.report(&agent, ended());
    wait_for("it broke\x1b[201~\r");
    // The next one once the agent dealt with the first.
    shared
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnStarted));
    assert!(!asked().contains("Why?"));
    shared.client.report(&agent, ended());
    wait_for("> Why?\x1b[201~\r");
    let said = asked();
    assert!(
        said.starts_with("A check of pull request 7 failed on GitHub. "),
        "{said:?}"
    );
    assert_eq!(said.matches("it broke").count(), 1, "{said:?}");
    assert!(said.contains("ada, who has rights on the repository, wrote:"));
    assert!(!said.contains("Nice."), "{said:?}");
}

impl Shared {
    fn choose(&self, on: bool) -> ClientRequest {
        ClientRequest::SetPullRequests {
            repository: "app".to_owned(),
            on,
        }
    }

    fn fetch(&mut self) {
        self.client.expect_ok(ClientRequest::FetchRemotes {
            repository: "app".to_owned(),
            unless_within_seconds: 0,
        });
    }

    fn head(&self) -> String {
        git(&self.fix, &["rev-parse", "HEAD"])
    }

    /// Has GitHub say this of pull request 7, whose branch is as it was
    /// pushed.
    fn says(&self, state: &str, merge: &str, checks: &str) {
        let head = self.pushed();
        self.github(
            "list",
            &format!(
                r#"[{{"number":7,"state":"{state}","headRefOid":"{head}","baseRefName":"main",
                    "mergeStateStatus":"{merge}","statusCheckRollup":[{{}}]}}]"#
            ),
        );
        self.github("checks", checks);
    }

    /// Starts an agent in the worktree, which is at rest.
    fn start_agent(&mut self) -> SessionId {
        let claude = text(&write_program(
            &self.directory.0.path().join("bin").join("claude"),
            FAKE_CLAUDE,
        ));
        let agent = self.client.try_create(CreateSession {
            program: claude,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", "fix")),
            ..CreateSession::default()
        });
        let agent = agent.expect("the agent starts").id;
        let started = AgentEvent::new(AgentEventKind::Started);
        self.client.report(&agent, started);
        agent
    }

    fn mark_ready(&mut self, session: Option<&SessionId>) {
        let reply = self.client.request(ClientRequest::MarkReady {
            directory: text(&self.fix),
            summary: "One".to_owned(),
            session: session.cloned(),
            answers: Vec::new(),
            card: Card {
                for_you: "The bones turn.".to_owned(),
                ..Card::default()
            },
        });
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
    }

    /// Waits until the branch was pushed as it is.
    fn wait_for_the_push(&self) {
        let deadline = Instant::now() + PATIENCE;
        while self.pushed() != self.head() {
            assert!(Instant::now() < deadline, "it was not pushed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn merge(&self) -> ClientRequest {
        ClientRequest::MergeWorktree {
            repository: "app".to_owned(),
            name: "fix".to_owned(),
            head: self.head(),
            close: Vec::new(),
            delete_branch: true,
        }
    }
}

const FAILED: &str = r#"[{"name":"tests","workflow":"CI","bucket":"fail",
    "link":"https://github.com/someone/app/actions/runs/1/job/23"}]"#;

#[test]
fn a_repository_chooses_pull_requests_once_github_can_be_asked() {
    let mut shared = Shared::new();
    let chosen = |client: &mut TestClient| {
        let ServerReply::Repositories(repositories) =
            client.request(ClientRequest::ListRepositories)
        else {
            panic!("no repositories");
        };
        repositories[0].pull_requests
    };
    let refused = shared.client.expect_error(shared.choose(true));
    assert!(refused.message.contains("https://cli.github.com"));
    shared.install();
    shared.github("repository", r#"{"nameWithOwner":"a/b"}"#);
    let refused = shared.client.expect_error(shared.choose(true));
    assert!(refused.message.contains("squashed"), "{refused:?}");
    assert!(!chosen(&mut shared.client));
    shared.was_asked();

    // Nothing is asked for a repository that did not choose it.
    shared.mark_ready(None);
    shared.fetch();
    assert!(shared.was_asked().is_empty());
    shared.github(
        "repository",
        r#"{"nameWithOwner":"someone/app","visibility":"PUBLIC","mergeCommitAllowed":true}"#,
    );
    shared.client.expect_ok(shared.choose(true));
    assert!(chosen(&mut shared.client));
    assert!(shared.client.worktrees("app")[1].by_pull_request);
    // The worktree that is ready may have one.
    assert_eq!(shared.was_asked(), ["repo view", "pr list"]);
    shared.fetch();
    assert_eq!(shared.was_asked(), ["pr list"]);
    // Nobody asks more often than the remotes are.
    shared.client.expect_ok(ClientRequest::FetchRemotes {
        repository: String::new(),
        unless_within_seconds: 3600,
    });
    assert!(shared.was_asked().is_empty());

    // What the user is shown before anything is sent: what the agent said,
    // and what goes with it.
    git(
        &shared.app,
        &["commit", "--quiet", "--allow-empty", "-m", "unsent"],
    );
    let prepare = shared.ask(PullRequestRequest::Prepare);
    let ServerReply::PullRequestDraft(draft) = shared.client.request(prepare) else {
        panic!("no draft");
    };
    assert_eq!(
        *draft,
        PullRequestDraft {
            head: shared.head(),
            title: "One".to_owned(),
            text: "The bones turn.".to_owned(),
            base: "main".to_owned(),
            besides: 1,
            repository: "someone/app".to_owned(),
            audience: Audience::Everyone,
        }
    );
    assert_eq!(shared.pushed(), "");

    // They are not merged together, nor on this machine.
    let close: Vec<SessionId> = (shared.client.list().into_iter())
        .map(|session| session.id)
        .collect();
    let together = shared.client.expect_error(ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Merge(MergeTogether {
            worktrees: vec![Candidate {
                name: "fix".to_owned(),
                head: shared.head(),
            }],
            close: close.clone(),
            ..MergeTogether::default()
        }),
    });
    assert!(together.message.contains("by pull request"), "{together:?}");
    let ClientRequest::MergeWorktree {
        repository,
        name,
        head,
        delete_branch,
        ..
    } = shared.merge()
    else {
        unreachable!()
    };
    let refused = shared.client.expect_error(ClientRequest::MergeWorktree {
        repository,
        name,
        head,
        close,
        delete_branch,
    });
    assert!(
        refused.message.contains("has no pull request"),
        "{refused:?}"
    );
    shared.client.expect_ok(shared.choose(false));
    assert!(!chosen(&mut shared.client));
}

#[test]
fn a_check_that_failed_goes_to_the_agent_by_itself_and_its_correction_is_pushed() {
    let mut shared = Shared::new();
    shared.install();
    shared.client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    shared.client.expect_ok(shared.choose(true));
    shared.client.request(shared.open("One"));
    let file = shared.fix.with_file_name("fix.asked");
    let asked = || std::fs::read_to_string(&file).unwrap_or_default();
    let times = || asked().matches("it broke").count();

    // Nobody can be told: its log is not even read.
    shared.says("OPEN", "UNSTABLE", FAILED);
    shared.fetch();
    assert!(!shared.was_asked().contains(&"run view".to_owned()));
    let agent = shared.start_agent();
    // Another check still runs: what failed is told once, with the rest.
    let running = FAILED.replace(
        "}]",
        r#"},{"name":"site","bucket":"pending","link":"https://example.org"}]"#,
    );
    shared.says("OPEN", "UNSTABLE", &running);
    shared.fetch();
    assert!(!shared.was_asked().contains(&"run view".to_owned()));

    for round in 1..=3 {
        shared.says("OPEN", "UNSTABLE", FAILED);
        shared.client.events.clear();
        shared.fetch();
        let deadline = Instant::now() + PATIENCE;
        while shared.listed().is_none_or(|known| known.told < round) {
            assert!(Instant::now() < deadline, "it was not told: {:?}", asked());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(shared.listed().is_some_and(|known| known.told_of_head));
        shared.was_asked();
        shared.fetch();
        assert!(!shared.was_asked().contains(&"run view".to_owned()));
        let turn = |kind| AgentEvent::new(kind);
        shared
            .client
            .report(&agent, turn(AgentEventKind::TurnStarted));
        // What it commits waits for it to say that it is ready.
        let message = format!("correct {round}");
        git(
            &shared.fix,
            &["commit", "--quiet", "--allow-empty", "-m", &message],
        );
        shared.fetch();
        assert_ne!(shared.pushed(), shared.head());
        shared.mark_ready(Some(&agent));
        shared.wait_for_the_push();
        shared
            .client
            .report(&agent, turn(AgentEventKind::TurnEnded));
    }
    let deadline = Instant::now() + PATIENCE;
    while times() < 3 {
        assert!(Instant::now() < deadline, "it was not told: {:?}", asked());
        std::thread::sleep(Duration::from_millis(5));
    }

    // Then it is for the user, who can still send it.
    shared.says("OPEN", "UNSTABLE", FAILED);
    shared.was_asked();
    shared.fetch();
    assert!(!shared.was_asked().contains(&"run view".to_owned()));
    let known = shared.listed().expect("it is known");
    assert_eq!((known.told, known.told_of_head), (3, false));
    let tell = shared.ask(PullRequestRequest::TellCheck {
        job: "23".to_owned(),
    });
    shared.client.expect_ok(tell);
    let deadline = Instant::now() + PATIENCE;
    while times() < 4 {
        assert!(Instant::now() < deadline, "it was not told: {:?}", asked());
        std::thread::sleep(Duration::from_millis(5));
    }
    // What it does then is not pushed by itself.
    git(
        &shared.fix,
        &["commit", "--quiet", "--allow-empty", "-m", "a fourth"],
    );
    shared.mark_ready(Some(&agent));
    std::thread::sleep(Duration::from_millis(300));
    assert_ne!(shared.pushed(), shared.head());
}

#[test]
fn github_merges_a_pull_request_and_the_main_working_tree_follows() {
    let mut shared = Shared::new();
    shared.install();
    shared.client.expect_ok(shared.choose(true));
    // The shell of the worktree is closed with it.
    let close: Vec<SessionId> = (shared.client.list().into_iter())
        .map(|session| session.id)
        .collect();
    let merge = |shared: &Shared| {
        let ClientRequest::MergeWorktree {
            repository,
            name,
            head,
            delete_branch,
            ..
        } = shared.merge()
        else {
            unreachable!()
        };
        ClientRequest::MergeWorktree {
            repository,
            name,
            head,
            close: close.clone(),
            delete_branch,
        }
    };
    shared.client.request(shared.open("One"));
    let before = git(&shared.app, &["rev-parse", "HEAD"]);
    shared.was_asked();

    let refused = |shared: &mut Shared, why: &str| {
        let request = merge(shared);
        let error = shared.client.expect_error(request);
        assert!(error.message.contains(why), "{error:?}");
        assert!(!shared.was_asked().contains(&"pr merge".to_owned()));
        assert!(shared.fix.is_dir());
    };
    shared.says("OPEN", "UNSTABLE", FAILED);
    refused(&mut shared, "a check failed");
    shared.says("CLOSED", "CLEAN", "[]");
    refused(&mut shared, "closed on GitHub");
    // The worktree has more than what GitHub would merge.
    shared.says("OPEN", "CLEAN", "[]");
    git(
        &shared.fix,
        &["commit", "--quiet", "--allow-empty", "-m", "later"],
    );
    refused(&mut shared, "push it");
    shared.client.expect_ok(ClientRequest::PushBranch {
        repository: "app".to_owned(),
        name: "fix".to_owned(),
        commit: String::new(),
    });
    shared.says("OPEN", "CLEAN", "[]");
    // The main working tree could not follow: it is known beforehand.
    git(
        &shared.app,
        &["commit", "--quiet", "--allow-empty", "-m", "apart"],
    );
    refused(&mut shared, "push main first");
    git(&shared.app, &["reset", "--quiet", "--hard", &before]);

    let head = shared.head();
    let request = merge(&shared);
    shared.client.expect_ok(request);
    assert!(shared.was_asked().contains(&"pr merge".to_owned()));
    let parents = git(&shared.app, &["log", "-1", "--format=%P"]);
    assert_eq!(parents, format!("{before} {head}"));
    assert!(!shared.fix.exists());
    assert_eq!(git(&shared.app, &["branch", "--list", "fix"]), "");
    assert_eq!(shared.client.worktrees("app").len(), 1);
}

#[test]
fn a_correction_is_pushed_once_its_review_ended_well() {
    let mut shared = Shared::new();
    shared.install();
    shared.client.expect_ok(shared.choose(true));
    shared.client.request(shared.open("One"));
    let agent = shared.start_agent();
    shared.says("OPEN", "UNSTABLE", FAILED);
    shared.fetch();
    let deadline = Instant::now() + PATIENCE;
    while shared.listed().is_none_or(|known| known.told == 0) {
        assert!(Instant::now() < deadline, "it was not told");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(shared.fix.join("wheel"), "scrolls\n").expect("write a file");
    git(&shared.fix, &["add", "wheel"]);
    git(&shared.fix, &["commit", "--quiet", "--message", "Scroll"]);
    shared.client.events.clear();
    shared.mark_ready(Some(&agent));
    let added = shared
        .client
        .event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    let ServerEvent::SessionAdded(reviewer) = added else {
        unreachable!()
    };
    assert!(reviewer.is_reviewer());
    std::thread::sleep(Duration::from_millis(200));
    assert_ne!(shared.pushed(), shared.head());
    let reply = shared.client.request(ClientRequest::Reviewed {
        session: reviewer.id.clone(),
        verdict: verdict(false),
    });
    assert!(matches!(reply, ServerReply::Note(_)), "{reply:?}");
    shared.wait_for_the_push();
}

/// The daemon of another test directory, as the link reaches it: without
/// one, and with git from its files.
struct OtherDaemon {
    /// What it is called here, and what this one is called there.
    name: &'static str,
    called: &'static str,
    socket: PathBuf,
    /// Where its repositories are.
    root: PathBuf,
    /// Told of it, once something watches.
    told: Mutex<Option<Told>>,
    /// The connections to it, for a test to cut them; `None` while it is
    /// away.
    connections: Mutex<Option<Vec<UnixStream>>>,
}

type Told = Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>;

impl OtherDaemon {
    fn new(name: &'static str, called: &'static str, directory: &TestDir) -> Arc<Self> {
        Arc::new(Self {
            name,
            called,
            socket: directory.0.daemon_socket(),
            root: directory.0.path().to_owned(),
            told: Mutex::new(None),
            connections: Mutex::new(Some(Vec::new())),
        })
    }

    /// The link hears it on the network, or no longer does.
    fn heard(&self, heard: bool) {
        if heard {
            let mut connections = self.connections.lock().expect("not poisoned");
            connections.get_or_insert_default();
        }
        let told = self.told.lock().expect("not poisoned");
        told.as_ref().expect("it is watched")(Some(vec![PairedComputer {
            name: self.name.to_owned(),
            heard,
            ..PairedComputer::default()
        }]));
    }

    /// Cuts the connections to it, as when it leaves the network.
    fn leave(&self) {
        self.heard(false);
        let cut = self.connections.lock().expect("not poisoned").take();
        for connection in cut.into_iter().flatten() {
            let _ = connection.shutdown(std::net::Shutdown::Both);
        }
    }
}

struct FollowingDaemon {
    connection: UnixStream,
    requests: Mutex<Sender<UnixStream, ClientMessage>>,
    replies: Mutex<mpsc::Receiver<ServerReply>>,
}

impl FollowingDaemon {
    fn ask(&self, request: ClientRequest) -> Result<ServerReply, String> {
        self.requests
            .lock()
            .expect("not poisoned")
            .send(&ClientMessage { id: 1, request })
            .map_err(|error| error.to_string())?;
        let replies = self.replies.lock().expect("not poisoned");
        replies.recv().map_err(|error| error.to_string())
    }
}

impl Following for FollowingDaemon {
    fn mains(&self) -> Result<Vec<MainBranch>, String> {
        match self.ask(ClientRequest::ListMains { follow: true })? {
            ServerReply::Mains(mains) => Ok(mains),
            other => panic!("expected the main branches, got {other:?}"),
        }
    }

    fn place(&self, repository: &str) -> Result<(Vec<SessionInfo>, Vec<WorktreeInfo>), String> {
        let repository = repository.to_owned();
        let sessions = self.ask(ClientRequest::ListSessions)?;
        let worktrees = self.ask(ClientRequest::ListWorktrees { repository })?;
        match (sessions, worktrees) {
            (ServerReply::Sessions(sessions), ServerReply::Worktrees(worktrees)) => {
                Ok((sessions, worktrees))
            }
            other => panic!("expected who is there, got {other:?}"),
        }
    }

    fn watch(&self) -> Result<(), String> {
        let reply = self.ask(ClientRequest::Subscribe)?;
        assert_eq!(reply, ServerReply::Ok);
        Ok(())
    }
}

impl Drop for FollowingDaemon {
    fn drop(&mut self) {
        let _ = self.connection.shutdown(std::net::Shutdown::Both);
    }
}

impl OtherComputers for OtherDaemon {
    fn watch(&self, told: Told) {
        *self.told.lock().expect("not poisoned") = Some(told);
        self.heard(true);
    }

    fn reach(&self, computer: &str) -> Result<Arc<dyn Reaching>, String> {
        assert_eq!(computer, self.name);
        let mut connections = self.connections.lock().expect("not poisoned");
        let connections = connections.as_mut().ok_or("it does not answer")?;
        let stream = UnixStream::connect(&self.socket).map_err(|error| error.to_string())?;
        connections.push(stream.try_clone().expect("clone the socket"));
        Ok(Arc::new(ReachingDaemon {
            stream,
            called: self.called,
        }))
    }

    fn source(&self, computer: &str, repository: &str) -> Result<Source, String> {
        assert_eq!(computer, self.name);
        Ok(Source {
            url: text(&self.root.join(repository)),
            env: Vec::new(),
        })
    }
}

struct ReachingDaemon {
    stream: UnixStream,
    called: &'static str,
}

impl Reaching for ReachingDaemon {
    fn give_up(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    fn wait(
        &self,
        told: Box<dyn Fn(FromComputer) + Send + Sync>,
    ) -> Result<Box<dyn Following>, String> {
        let mut stream = self.stream.try_clone().expect("clone the socket");
        handshake::connect(&mut stream, Protocol::Client, "test link")
            .map_err(|error| error.to_string())?;
        let reading = stream.try_clone().expect("clone the socket");
        let connection = stream.try_clone().expect("clone the socket");
        let mut requests = Sender::new(stream);
        requests
            .send(&ClientMessage {
                id: 0,
                request: ClientRequest::ComesFrom {
                    computer: self.called.to_owned(),
                },
            })
            .map_err(|error| error.to_string())?;
        let (answer, replies) = mpsc::channel();
        thread::spawn(move || {
            let mut messages = Receiver::<_, ServerMessage>::new(BufReader::new(reading));
            while let Ok(message) = messages.receive() {
                match message {
                    ServerMessage::Reply { reply, .. } => {
                        let _ = answer.send(reply);
                    }
                    ServerMessage::Event(ServerEvent::MainsChanged(mains)) => {
                        told(FromComputer::Mains(mains));
                    }
                    ServerMessage::Event(ServerEvent::SessionAdded(info)) => {
                        if !info.agent.is_empty() {
                            told(FromComputer::Agents);
                        }
                    }
                    ServerMessage::Event(ServerEvent::SessionRemoved(_)) => {
                        told(FromComputer::Agents);
                    }
                    // What a daemon that subscribed is told besides.
                    ServerMessage::Event(_) => {}
                    other => panic!("not what was asked for: {other:?}"),
                }
            }
            drop(answer);
            told(FromComputer::Gone);
        });
        Ok(Box::new(FollowingDaemon {
            connection,
            requests: Mutex::new(requests),
            replies: Mutex::new(replies),
        }))
    }
}

/// Two computers with a clone each of the repository `app`, whose daemons
/// follow each other.
struct TwoComputers {
    laptop: TestDir,
    desktop: TestDir,
    /// How each reaches the other.
    to_desktop: Arc<OtherDaemon>,
    to_laptop: Arc<OtherDaemon>,
    /// A client of each, which subscribed.
    at_laptop: TestClient,
    at_desktop: TestClient,
    _daemons: [Daemon; 2],
}

impl TwoComputers {
    fn new() -> Self {
        let (laptop, desktop) = (TestDir::new(), TestDir::new());
        let app = laptop.repository("app");
        std::fs::create_dir_all(desktop.0.path()).expect("create the directory");
        git(desktop.0.path(), &["clone", "--quiet", &text(&app), "app"]);
        // The merge commit of a join is one of the user.
        for app in [&app, &desktop.0.path().join("app")] {
            git(app, &["config", "user.name", "Test"]);
            git(app, &["config", "user.email", "test@example.invalid"]);
        }
        let to_desktop = OtherDaemon::new("desktop", "laptop", &desktop);
        let to_laptop = OtherDaemon::new("laptop", "desktop", &laptop);
        let start = |directory: &TestDir, other: &Arc<OtherDaemon>| {
            Daemon::start(DaemonConfig {
                others: Some(Arc::clone(other) as Arc<dyn OtherComputers>),
                ..directory.config()
            })
            .expect("the daemon starts")
        };
        let daemons = [start(&laptop, &to_desktop), start(&desktop, &to_laptop)];
        let client = |directory: &TestDir| {
            let mut client = directory.client();
            client.expect_ok(ClientRequest::Subscribe);
            let path = directory.0.path().join("app");
            client.add_repository(&path, "").expect("added");
            client
        };
        Self {
            at_laptop: client(&laptop),
            at_desktop: client(&desktop),
            laptop,
            desktop,
            to_desktop,
            to_laptop,
            _daemons: daemons,
        }
    }

    fn apart(&self) {
        self.to_desktop.leave();
        self.to_laptop.leave();
    }

    fn together(&self) {
        self.to_desktop.heard(true);
        self.to_laptop.heard(true);
    }
}

/// Commits a file in a directory, with git alone. Returns the commit.
fn commit(directory: &Path, file: &str) -> String {
    std::fs::write(directory.join(file), format!("{file}\n")).expect("write a file");
    git(directory, &["add", file]);
    git(directory, &["commit", "--quiet", "--message", file]);
    git(directory, &["rev-parse", "HEAD"])
}

/// Lists the worktrees of `app` until its main one is as wanted.
fn main_until(client: &mut TestClient, wanted: impl Fn(&WorktreeInfo) -> bool) -> WorktreeInfo {
    loop {
        // What happens during the listing has it listed again.
        client.events.clear();
        let main = client.worktrees("app").swap_remove(0);
        if wanted(&main) {
            return main;
        }
        client.event(|event| *event == ServerEvent::WorktreesChanged);
    }
}

#[test]
fn main_branches_follow_each_other_while_the_computers_are_together() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let desktop = two.desktop.0.path().join("app");

    // A commit made by git alone is seen when the worktrees are listed.
    let first = commit(&laptop, "first");
    main_until(&mut two.at_laptop, |main| main.head == first);
    let main = main_until(&mut two.at_desktop, |main| main.head == first);
    assert_eq!(main.mains, []);
    assert!(desktop.join("first").exists(), "the files came too");
    assert_eq!(
        git(&desktop, &["rev-parse", "refs/gypaete/laptop/main"]),
        first
    );

    // And the other way. Only the main branch goes: neither the branches
    // that are being worked on nor the tags are published.
    git(&desktop, &["branch", "secret"]);
    git(&desktop, &["tag", "mine"]);
    let second = commit(&desktop, "second");
    main_until(&mut two.at_desktop, |main| main.head == second);
    main_until(&mut two.at_laptop, |main| main.head == second);
    let references = git(&laptop, &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(references, "refs/gypaete/desktop/main\nrefs/heads/main");

    // What happened while they were apart comes when they meet again.
    two.apart();
    let third = commit(&laptop, "third");
    main_until(&mut two.at_laptop, |main| main.head == third);
    assert_eq!(git(&desktop, &["rev-parse", "main"]), second);
    two.together();
    main_until(&mut two.at_desktop, |main| main.head == third);
}

#[test]
fn main_branches_that_parted_stay_where_they_are_and_are_told() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let desktop = two.desktop.0.path().join("app");
    let shared = commit(&laptop, "shared");
    main_until(&mut two.at_laptop, |main| main.head == shared);
    main_until(&mut two.at_desktop, |main| main.head == shared);

    two.apart();
    let here = commit(&laptop, "here");
    commit(&desktop, "there");
    let there = commit(&desktop, "more");
    main_until(&mut two.at_laptop, |main| main.head == here);
    main_until(&mut two.at_desktop, |main| main.head == there);
    two.together();
    let parted = |computer: &str, ahead, behind| OtherMain {
        computer: computer.to_owned(),
        ahead,
        behind,
        trouble: String::new(),
    };
    let main = main_until(&mut two.at_laptop, |main| !main.mains.is_empty());
    assert_eq!(
        (main.head, main.mains),
        (here, vec![parted("desktop", 1, 2)])
    );
    let main = main_until(&mut two.at_desktop, |main| !main.mains.is_empty());
    assert_eq!(
        (main.head, main.mains),
        (there, vec![parted("laptop", 2, 1)])
    );

    // Once one has all of the other, nothing is parted any more.
    git(
        &laptop,
        &["merge", "--quiet", "--no-edit", "refs/gypaete/desktop/main"],
    );
    let joined = git(&laptop, &["rev-parse", "HEAD"]);
    let main = main_until(&mut two.at_laptop, |main| main.head == joined);
    assert_eq!(main.mains, []);
    let main = main_until(&mut two.at_desktop, |main| main.head == joined);
    assert_eq!(main.mains, []);
}

#[test]
fn a_main_branch_is_not_brought_forward_over_what_is_not_committed() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let desktop = two.desktop.0.path().join("app");
    let before = git(&desktop, &["rev-parse", "main"]);
    std::fs::write(desktop.join("notes"), "mine\n").expect("write a file");
    let first = commit(&laptop, "notes");
    main_until(&mut two.at_laptop, |main| main.head == first);
    // It is behind first, and then says why it stays so.
    let main = main_until(&mut two.at_desktop, |main| {
        main.mains.iter().any(|other| !other.trouble.is_empty())
    });
    assert_eq!(main.head, before);
    let [other] = main.mains.as_slice() else {
        panic!("one other computer: {:?}", main.mains);
    };
    assert_eq!((other.ahead, other.behind), (0, 1));
    assert!(other.trouble.contains("notes"), "{other:?}");
    let kept = std::fs::read_to_string(desktop.join("notes")).expect("read the file");
    assert_eq!(kept, "mine\n");

    // Out of the way, it goes forward the next time something happens.
    std::fs::remove_file(desktop.join("notes")).expect("remove the file");
    let second = commit(&laptop, "second");
    main_until(&mut two.at_laptop, |main| main.head == second);
    let main = main_until(&mut two.at_desktop, |main| main.head == second);
    assert_eq!(main.mains, []);
}

#[test]
fn a_main_branch_follows_only_the_same_branch_of_the_same_repository() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let desktop = two.desktop.0.path().join("app");
    let first = commit(&laptop, "first");
    main_until(&mut two.at_laptop, |main| main.head == first);
    main_until(&mut two.at_desktop, |main| main.head == first);

    // Another branch is checked out there: it is left alone.
    git(&desktop, &["checkout", "--quiet", "-b", "other"]);
    main_until(&mut two.at_desktop, |main| main.branch == "other");
    let second = commit(&laptop, "second");
    main_until(&mut two.at_laptop, |main| main.head == second);
    // A repository that only one of them has comes in after it.
    let site = two.laptop.repository("site");
    two.at_laptop.add_repository(&site, "").expect("added");
    let mains = |client: &mut TestClient| match client
        .request(ClientRequest::ListMains { follow: false })
    {
        ServerReply::Mains(mains) => mains,
        other => panic!("expected the main branches, got {other:?}"),
    };
    assert_eq!(mains(&mut two.at_laptop).len(), 2);
    assert_eq!(
        git(&desktop, &["rev-parse", "main", "other"]),
        format!("{first}\n{first}")
    );

    // Back on it, it follows again.
    git(&desktop, &["checkout", "--quiet", "main"]);
    let main = main_until(&mut two.at_desktop, |main| main.head == second);
    assert_eq!(main.branch, "main");
}

#[test]
fn worktrees_a_followed_main_branch_makes_late_are_asked_to_take_it_in() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let first = commit(&laptop, "first");
    main_until(&mut two.at_laptop, |main| main.head == first);
    main_until(&mut two.at_desktop, |main| main.head == first);

    let claude = text(&write_program(
        &two.desktop.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    let client = &mut two.at_desktop;
    let session = client
        .try_create(CreateSession {
            program: claude,
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            cwd: "/".to_owned(),
            size: GridSize::new(80, 8),
            worktree: Some(branch("app", "late")),
            ..CreateSession::default()
        })
        .expect("the agent starts");
    let path = two.desktop.worktree("app", "late");
    commit(&path, "first-of-late");
    // It changes the same file as what comes: it cannot be merged as it is.
    std::fs::write(path.join("README"), "late\n").expect("write a file");
    git(&path, &["commit", "--quiet", "--all", "--message", "late"]);
    client.report(&session.id, AgentEvent::new(AgentEventKind::Started));
    client.status(&session.id, Status::Idle);
    let ready = client.request(ClientRequest::MarkReady {
        directory: text(&path),
        summary: String::new(),
        session: Some(session.id.clone()),
        answers: Vec::new(),
        card: Card::default(),
    });
    assert!(matches!(ready, ServerReply::Comparison(_)), "{ready:?}");

    std::fs::write(laptop.join("README"), "two\n").expect("write a file");
    git(&laptop, &["commit", "--quiet", "--all", "--message", "two"]);
    let two_ = git(&laptop, &["rev-parse", "HEAD"]);
    main_until(&mut two.at_laptop, |main| main.head == two_);
    wait_for_update(&mut two.at_desktop, "late", Some(&UpdateStep::Asked));
}

impl TwoComputers {
    /// Has each main branch get a commit of its own while the computers are
    /// apart, and tells once both say that they parted. Each commit writes
    /// its text to the file that is given.
    fn part(&mut self, here: (&str, &str), there: (&str, &str)) {
        self.apart();
        for (client, directory, (file, words)) in [
            (&mut self.at_laptop, &self.laptop, here),
            (&mut self.at_desktop, &self.desktop, there),
        ] {
            let app = directory.0.path().join("app");
            std::fs::write(app.join(file), words).expect("write a file");
            git(&app, &["add", file]);
            git(&app, &["commit", "--quiet", "--message", words]);
            let head = git(&app, &["rev-parse", "HEAD"]);
            main_until(client, |main| main.head == head);
        }
        self.together();
        for client in [&mut self.at_laptop, &mut self.at_desktop] {
            main_until(client, |main| {
                main.mains.first().is_some_and(OtherMain::has_parted)
            });
        }
    }

    fn join(&mut self, env: Vec<(String, String)>) -> ServerReply {
        self.at_laptop.request(ClientRequest::JoinMain {
            repository: "app".to_owned(),
            computer: "desktop".to_owned(),
            start: StartSession { env, ..start() },
        })
    }
}

fn said(reply: ServerReply) -> String {
    match reply {
        ServerReply::Note(said) => said,
        other => panic!("expected what was done, got {other:?}"),
    }
}

#[test]
fn main_branches_that_parted_are_joined_on_request_and_the_other_follows() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    let nothing = two.at_laptop.expect_error(ClientRequest::JoinMain {
        repository: "app".to_owned(),
        computer: "tablet".to_owned(),
        start: start(),
    });
    assert!(
        nothing.message.contains("nothing was fetched"),
        "{nothing:?}"
    );

    two.part(("here", "here"), ("there", "there"));
    let done = said(two.join(Vec::new()));
    assert!(done.contains("No test ran"), "{done}");
    let joined = git(&laptop, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(&laptop, &["log", "-1", "--format=%s"]),
        "Merge branch 'main' of desktop"
    );
    for file in ["here", "there"] {
        assert!(laptop.join(file).exists(), "{file}");
    }
    for client in [&mut two.at_laptop, &mut two.at_desktop] {
        let main = main_until(client, |main| main.head == joined);
        assert_eq!(main.mains, []);
    }
    let again = said(two.join(Vec::new()));
    assert!(again.contains("nothing to join"), "{again}");
}

#[test]
fn joined_main_branches_are_tested_before_main_moves() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    // Tested without what the other one adds, it fails.
    write_program(
        &laptop.join(".gypaete/check"),
        "#!/bin/sh\ntest -e here && test -e there && test -e go\n",
    );
    git(&laptop, &["add", ".gypaete"]);
    git(&laptop, &["commit", "--quiet", "--message", "check"]);
    let head = git(&laptop, &["rev-parse", "HEAD"]);
    main_until(&mut two.at_laptop, |main| main.head == head);
    main_until(&mut two.at_desktop, |main| main.head == head);
    two.part(("here", "here"), ("there", "there"));
    let parted = git(&laptop, &["rev-parse", "HEAD"]);

    assert_eq!(two.join(Vec::new()), ServerReply::Ok);
    let merge = |client: &mut TestClient| {
        let mut worktrees = client.worktrees("app").into_iter();
        worktrees.find_map(|worktree| worktree.together)
    };
    let failed = loop {
        let told = merge(&mut two.at_laptop).expect("it is under way");
        if matches!(told.step, TogetherStep::Failed(_)) {
            break told;
        }
        two.at_laptop
            .event(|event| *event == ServerEvent::WorktreesChanged);
    };
    assert_eq!(failed.members[0].name, "main of desktop");
    assert_eq!(failed.members[0].branch, "main of desktop");
    assert_eq!(git(&laptop, &["rev-parse", "HEAD"]), parted);
    // Another one waits for it.
    let twice = two.join(Vec::new());
    assert!(matches!(twice, ServerReply::Error(_)), "{twice:?}");
    two.at_laptop.expect_ok(ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Cancel,
    });

    // With what it lacked, main goes forward, and the other follows.
    let go = commit(&laptop, "go");
    main_until(&mut two.at_laptop, |main| main.head == go);
    assert_eq!(two.join(Vec::new()), ServerReply::Ok);
    let main = main_until(&mut two.at_laptop, |main| main.head != go);
    main_until(&mut two.at_desktop, |other| other.head == main.head);
    let merged = two
        .at_laptop
        .event(|event| matches!(event, ServerEvent::MergedTogether(_)));
    let ServerEvent::MergedTogether(merged) = merged else {
        unreachable!("one that says what was merged");
    };
    assert_eq!(merged.names, ["main of desktop"]);
    assert_eq!(merged.left, Vec::<String>::new());
}

#[test]
fn main_branches_that_conflict_are_handed_to_an_agent() {
    let mut two = TwoComputers::new();
    let laptop = two.laptop.0.path().join("app");
    two.part(("README", "here\n"), ("README", "there\n"));
    let before = git(&laptop, &["rev-parse", "HEAD"]);
    two.laptop.fake_agent();
    let bin = two.laptop.0.path().join("bin");
    let path = std::env::var("PATH").expect("a PATH");
    let env = vec![("PATH".to_owned(), format!("{}:{path}", bin.display()))];
    let session = match two.join(env.clone()) {
        ServerReply::Session(session) => session,
        other => panic!("expected the session of an agent, got {other:?}"),
    };
    assert_eq!(session.worktree, "join-desktop");
    assert_eq!(session.agent, "claude");
    let asked = session.args.join(" ");
    for part in ["git merge refs/gypaete/desktop/main", "- README"] {
        assert!(asked.contains(part), "{asked}");
    }
    assert_eq!(git(&laptop, &["rev-parse", "HEAD"]), before);
    let twice = two.join(env);
    let ServerReply::Error(twice) = twice else {
        panic!("one agent is enough, got {twice:?}");
    };
    assert!(twice.message.contains("join-desktop"), "{twice:?}");
}

/// What stands in for Betterleaks: it says where it runs, on what and with
/// which rules, then finds what its directory has a report of.
const FAKE_BETTERLEAKS: &str = r#"#!/bin/sh
here=$(dirname "$0")
{ pwd; printf '%s\n' "$@"; } >>"$here/asked"
printf '%s\n' "$BETTERLEAKS_CONFIG_TOML" >>"$here/rules"
printf '%s' "$TMPDIR" >"$here/aside" && touch "$TMPDIR/left"
[ -e "$here/report" ] || { echo '[]'; exit 0; }
cat "$here/report"
exit 9
"#;

impl Group {
    /// The daemon is started again with a stand-in for Betterleaks, and with
    /// these words of the user.
    fn with_leak_tools(&mut self, words: &str) -> PathBuf {
        let root = self.directory.0.path().join("leaks");
        let program = write_program(&root.join("betterleaks"), FAKE_BETTERLEAKS);
        std::fs::write(root.join("words"), words).expect("write a file");
        let tools = LeakTools {
            betterleaks: vec![root.join("missing"), program],
            words: root.join("words"),
        };
        self.with_tools(tools);
        root
    }

    fn with_tools(&mut self, leaks: LeakTools) {
        drop(self.daemon.take());
        let config = DaemonConfig {
            leaks,
            ..self.directory.config()
        };
        self.daemon = Some(Daemon::start(config).expect("the daemon starts"));
        self.client = self.directory.client();
        self.client.expect_ok(ClientRequest::Subscribe);
    }

    fn look(&mut self, name: &str, push: bool) -> Leaks {
        let look = LookForLeaks {
            repository: "app".to_owned(),
            name: name.to_owned(),
            push,
            env: Vec::new(),
        };
        self.look_for(look)
    }

    fn look_for(&mut self, look: LookForLeaks) -> Leaks {
        match self.client.request(ClientRequest::LookForLeaks(look)) {
            ServerReply::Leaks(leaks) => leaks,
            other => panic!("expected what was found, got {other:?}"),
        }
    }

    fn set_leaks(&mut self, repository: &str, on: bool) {
        self.client.expect_ok(ClientRequest::SetLeaks {
            repository: repository.to_owned(),
            on,
        });
    }
}

fn found(leaks: &Leaks) -> Vec<(&str, u32, &str)> {
    let one = |leak: &gypaete_proto::Leak| leak.line;
    let found = leaks.found.iter();
    found
        .map(|leak| (leak.path.as_str(), one(leak), leak.kind.as_str()))
        .collect()
}

const REPORT: &str = r#"[{"RuleID": "gypaete-email", "File": "a", "StartLine": 1,
    "Commit": "0123", "Match": "hidden", "Secret": "hidden"}]"#;

#[test]
fn what_should_not_leave_the_computer_is_looked_for_and_only_told() {
    let mut group = Group::new(&[], "exit 0");
    let tools = group.with_leak_tools("# a name\n\n  Zoé  \n");
    group.make("a", "a", "nothing\nby zoÉ\n");
    let (main, head) = (group.head(""), group.head("a"));

    let leaks = group.look("a", false);
    assert_eq!(leaks.looked, Looked::WithBetterleaks);
    assert_eq!((leaks.head.as_str(), leaks.trouble.as_str()), (&*head, ""));
    assert_eq!(found(&leaks), [("a", 2, "word of yours")]);
    // Only what the merge adds, from the main working tree.
    let asked = std::fs::read_to_string(tools.join("asked")).expect("it ran");
    assert_eq!(asked.lines().next(), Some(&*text(&group.app)));
    let commits = format!("--log-opts=--diff-merges=remerge {head} ^{main}\n");
    assert!(asked.contains(&commits), "{asked}");
    let rules = || std::fs::read_to_string(tools.join("rules")).expect("it ran");
    assert!(rules().contains("useDefault = true"));
    assert_eq!(leaks.rules, Vec::<String>::new());
    // What it put aside went with it.
    let aside = std::fs::read_to_string(tools.join("aside")).expect("it ran");
    assert!(aside.contains("gypaete-leaks-") && !Path::new(&aside).exists());

    std::fs::write(tools.join("report"), REPORT).expect("write a file");
    let leaks = group.look("a", false);
    assert_eq!(
        found(&leaks),
        [("a", 1, "e-mail address"), ("a", 2, "word of yours")]
    );
    assert!(!format!("{leaks:?}").contains("hidden"));

    // The rules of the repository are followed, and ours come on top.
    std::fs::write(group.app.join(".gitleaks.toml"), "").expect("write a file");
    std::fs::write(group.app.join(".gitleaksignore"), "").expect("write a file");
    std::fs::write(tools.join("asked"), "").expect("write a file");
    let leaks = group.look("a", false);
    assert_eq!(leaks.rules, [".gitleaks.toml", ".gitleaksignore"]);
    let asked = std::fs::read_to_string(tools.join("asked")).expect("it ran");
    assert!(asked.contains("--config=.gitleaks.toml\n"), "{asked}");
    assert!(rules().contains("path = \".gitleaks.toml\""));

    // A script of the repository takes its place. That of the worktree that
    // is looked at does not.
    let script = "#!/bin/sh\necho 'b c:7: a badge'\necho what\necho $* >\"$0.asked\"\n\
                  echo \"$FROM_THE_WINDOW $GYPAETE_REPOSITORY\" >\"$0.env\"\nexit 1\n";
    write_program(&group.app.join(".gypaete/scan"), script);
    let path = std::env::var("PATH").expect("there is one");
    let leaks = group.look_for(LookForLeaks {
        repository: "app".to_owned(),
        name: "a".to_owned(),
        push: false,
        env: vec![
            ("PATH".to_owned(), path),
            ("FROM_THE_WINDOW".to_owned(), "yes".to_owned()),
        ],
    });
    assert_eq!(leaks.looked, Looked::WithScript);
    assert_eq!(leaks.rules, Vec::<String>::new());
    // With the environment it is given, as the other scripts.
    let env = std::fs::read_to_string(group.app.join(".gypaete/scan.env"));
    let app = text(&group.app);
    assert_eq!(env.expect("it ran"), format!("yes {app}\n"));
    assert_eq!(
        found(&leaks),
        [
            ("", 0, "what"),
            ("a", 2, "word of yours"),
            ("b c", 7, "a badge")
        ]
    );
    let asked = std::fs::read_to_string(group.app.join(".gypaete/scan.asked"));
    assert_eq!(asked.expect("it ran"), format!("{head} ^{main}\n"));
    // One that fails says so, without what it wrote.
    write_program(
        &group.app.join(".gypaete/scan"),
        "#!/bin/sh\necho x >&2; exit 4",
    );
    let leaks = group.look("a", false);
    assert_eq!(
        leaks.trouble,
        ".gypaete/scan could not look: it ended with exit code 4"
    );
    assert_eq!(leaks.found.len(), 1);

    // Turned off, nothing runs; and it is kept.
    group.set_leaks("app", false);
    assert_eq!(group.look("a", false).looked, Looked::Off);
    assert_eq!(group.client.worktrees("app")[0].leaks, Some(false));
    group.with_leak_tools("");
    assert_eq!(group.look("a", false).looked, Looked::Off);
    group.set_leaks("app", true);
    group.set_leaks("", false);
    assert_eq!(group.look("a", false).looked, Looked::Off);
    assert_eq!(group.client.worktrees("app")[0].leaks, Some(true));
    let settings = |client: &mut TestClient| match client.request(ClientRequest::ReadLeakSettings) {
        ServerReply::LeakSettings(settings) => settings,
        other => panic!("expected the settings, got {other:?}"),
    };
    let told = settings(&mut group.client);
    assert!(!told.on && told.betterleaks.ends_with("leaks/betterleaks"));
    group.set_leaks("", true);
    assert!(settings(&mut group.client).on);
}

#[test]
fn a_word_of_the_user_is_looked_for_in_every_name_and_never_shown() {
    let mut group = Group::new(&[], "exit 0");
    std::fs::write(group.app.join(".gitattributes"), "*.csv -diff\n").expect("write a file");
    std::fs::write(group.app.join("old"), "a\nb\nc\nd\n").expect("write a file");
    git(&group.app, &["add", "."]);
    git(&group.app, &["commit", "--quiet", "-m", "attributes"]);
    group.with_leak_tools("zorglub\n");
    let in_a_name = ("", 0, "word of yours, in the name of a file");
    let hidden = "a file named with a word of yours";

    group.make("binary", "zorglub.png", "\0\u{1}");
    let leaks = group.look("binary", false);
    assert_eq!(found(&leaks), [in_a_name]);
    assert_eq!(leaks.unread, [hidden]);
    group.make("empty", "zorglub.txt", "");
    let leaks = group.look("empty", false);
    assert_eq!((found(&leaks), leaks.unread.len()), (vec![in_a_name], 0));
    group.make("csv", "zorglub.csv", "one\n");
    let leaks = group.look("csv", false);
    assert_eq!((found(&leaks), leaks.unread.len()), (vec![in_a_name], 0));
    // The attributes of a file say how git shows it, and hide nothing here.
    group.make("line", "x.csv", "by zorglub\n");
    let leaks = group.look("line", false);
    let in_a_line = ("x.csv", 1, "word of yours");
    assert_eq!((found(&leaks), leaks.unread.len()), (vec![in_a_line], 0));
    group.make("moved", "other", "");
    let moved = group.directory.worktree("app", "moved");
    git(&moved, &["mv", "old", "zorglub.md"]);
    git(&moved, &["commit", "--quiet", "-m", "move"]);
    assert_eq!(found(&group.look("moved", false)), [in_a_name]);
    // Where a line is does not tell the word either.
    group.make("place", "zorglub.md", "by zorglub\n");
    let leaks = group.look("place", false);
    assert_eq!(found(&leaks), [("", 0, "word of yours"), in_a_name]);
    assert!(!format!("{leaks:?}").to_lowercase().contains("zorglub"));
}

#[test]
fn a_push_is_looked_at_from_what_its_remote_has() {
    let mut group = Group::new(&[], "exit 0");
    let tools = group.with_leak_tools("");
    let hub = text(&group.directory.0.path().join("hub.git"));
    git(&group.app, &["init", "--quiet", "--bare", &hub]);
    git(&group.app, &["remote", "add", "origin", &hub]);
    git(&group.app, &["push", "--quiet", "origin", "main"]);
    // It has everything: there is nothing to look at.
    assert_eq!(group.look("", true).found, []);
    assert!(!tools.join("asked").exists());
    let there = group.head("");
    git(
        &group.app,
        &["commit", "--quiet", "--allow-empty", "-m", "b"],
    );
    assert_eq!(group.look("", true).trouble, "");
    let asked = std::fs::read_to_string(tools.join("asked")).expect("it ran");
    let commits = format!("remerge {} ^{there}\n", group.head(""));
    assert!(asked.contains(&commits), "{asked}");
}

#[test]
fn what_is_pushed_is_the_commit_that_was_looked_at() {
    let mut group = Group::new(&[], "exit 0");
    let hub = group.directory.0.path().join("hub.git");
    git(
        &group.app,
        &[
            "init",
            "--quiet",
            "--bare",
            "--initial-branch=main",
            &text(&hub),
        ],
    );
    git(&group.app, &["remote", "add", "origin", &text(&hub)]);
    let commit = |group: &Group, words: &str| {
        let args = ["commit", "--quiet", "--allow-empty", "-m", words];
        git(&group.app, &args);
        group.head("")
    };
    let push = |commit: &str| ClientRequest::PushBranch {
        repository: "app".to_owned(),
        name: String::new(),
        commit: commit.to_owned(),
    };
    let there = || git(&hub, &["rev-parse", "main"]);

    let looked_at = commit(&group, "one");
    assert_eq!(group.look("", true).head, looked_at);
    // Meanwhile, somebody commits: it stays here, and it is told.
    let later = commit(&group, "two");
    let pushed = group.client.request(push(&looked_at));
    assert_eq!(pushed, ServerReply::Pushed { left: 1 });
    assert_eq!(there(), looked_at);
    let follows = ["rev-parse", "--abbrev-ref", "main@{upstream}"];
    assert_eq!(git(&group.app, &follows), "origin/main");

    // What the branch no longer has is not pushed, nor what is no name of a
    // commit.
    git(&group.app, &["reset", "--quiet", "--hard", &looked_at]);
    let short = &looked_at[..12];
    for other in [&*later, short, "main", "--all"] {
        let refused = group.client.expect_error(push(other));
        assert!(refused.message.contains("no longer has"), "{refused:?}");
    }
    assert_eq!(there(), looked_at);
    // All of it, from a client that looks at nothing.
    let last = commit(&group, "three");
    group.client.expect_ok(push(""));
    assert_eq!(there(), last);
}

#[test]
fn a_merge_that_goes_by_itself_waits_for_the_user_when_something_is_found() {
    let mut group = Group::new(&[], "exit 0");
    let tools = group.with_leak_tools("");
    std::fs::write(tools.join("report"), REPORT).expect("write a file");
    group.make("a", "a", "work\n");
    group.make("b", "b", "work\n");
    let main = group.head("");
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let told = group.wait_for(&TogetherStep::Passed(String::new()));
    let kinds: Vec<_> = told.leaks.iter().map(|leak| leak.kind.as_str()).collect();
    assert_eq!(kinds, ["e-mail address"]);
    assert_eq!(group.head(""), main);
    // It is still known after another daemon.
    group.with_leak_tools("");
    let told = group.wait_for(&TogetherStep::Passed(String::new()));
    assert_eq!(told.leaks.len(), 1);
    // Nothing is refused to whoever agrees.
    let agree = TogetherRequest::Agree {
        head: group.head(FOLDER),
    };
    group.client.expect_ok(Group::asked(agree));
    group.wait_for_the_merge();
    assert_eq!(group.names(), [""]);

    // What the user was told of before is not looked at again.
    group.make("c", "c", "work\n");
    let seen = [group.head("c")];
    let merge = MergeTogether {
        worktrees: group.candidates(&["c"]),
        start: start(),
        // What is no name of a commit is not given to git.
        seen: vec!["--all".to_owned(), seen[0].clone()],
        ..MergeTogether::default()
    };
    std::fs::write(tools.join("asked"), "").expect("write a file");
    std::fs::remove_file(tools.join("report")).expect("there was one");
    group
        .client
        .expect_ok(Group::asked(TogetherRequest::Merge(merge)));
    group.wait_for_the_merge();
    let asked = std::fs::read_to_string(tools.join("asked")).expect("it ran");
    assert!(asked.contains(&format!(" ^{}\n", seen[0])), "{asked}");
}

#[test]
fn without_a_scanner_nothing_is_in_the_way_of_a_merge() {
    let mut group = Group::new(&["a"], "exit 0");
    let leaks = group.look("a", false);
    assert_eq!(leaks.looked, Looked::WithoutScanner);
    assert_eq!((leaks.found.len(), leaks.trouble.as_str()), (0, ""));
    let request = group.merge(&["a"]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(
        (merged.looked, &*merged.trouble),
        (Looked::WithoutScanner, "")
    );
}

#[test]
fn a_merge_that_could_not_be_looked_at_goes_by_itself_and_says_so() {
    let mut group = Group::new(&["a", "b"], "exit 0");
    write_program(
        &group.app.join(".gypaete/scan"),
        "#!/bin/sh\n[ -n \"$PATH\" ] && exit 4",
    );
    let request = group.merge(&["a", "b"]);
    group.client.expect_ok(request);
    let merged = group.wait_for_the_merge();
    assert_eq!(merged.names, ["a", "b"]);
    assert_eq!(merged.looked, Looked::WithScript);
    assert_eq!(
        merged.trouble,
        ".gypaete/scan could not look: it ended with exit code 4"
    );
}

impl Group {
    /// With the Betterleaks of the development shell and of `nix flake
    /// check`; nothing without it.
    fn with_betterleaks() -> Option<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let program = std::env::split_paths(&path)
            .map(|directory| directory.join("betterleaks"))
            .find(|program| program.is_file());
        if program.is_none() {
            eprintln!("skipped: there is no betterleaks on the PATH");
        }
        let program = program?;
        let mut group = Group::new(&[], "exit 0");
        group.with_tools(LeakTools {
            betterleaks: vec![program],
            words: PathBuf::new(),
        });
        Some(group)
    }

    /// A worktree with several files, committed and ready.
    fn make_all(&mut self, name: &str, files: &[(&str, &str)]) {
        // The first is made in a folder that is there.
        let first = files.iter().find(|(file, _)| !file.contains('/'));
        let (file, text) = first.expect("one at the top");
        self.make(name, file, text);
        let path = self.directory.worktree("app", name);
        for (file, text) in files {
            let file = path.join(file);
            let folder = file.parent().expect("it is in a folder");
            std::fs::create_dir_all(folder).expect("create a folder");
            std::fs::write(file, text).expect("write a file");
        }
        git(&path, &["add", "--force", "."]);
        git(&path, &["commit", "--quiet", "--amend", "-m", name]);
    }
}

/// What Betterleaks takes for a key, made up here so that this file has none.
fn a_key() -> String {
    format!(
        "token = \"ghp_{}\"\n",
        "a8Fk2LmQ9xZt4RvB7nYc1WsD6eJh3GpU5oKi"
    )
}

#[test]
fn two_things_side_by_side_are_both_found_on_their_own_lines() {
    let Some(mut group) = Group::with_betterleaks() else {
        return;
    };
    let (ip, ip6, mail) = ("51.15.7", "2a01:4f8:c17:abcd:", "@posteo");
    let lines = [
        // A line each, with nothing before nor after.
        format!("{ip}.21"),
        format!("{ip}.22"),
        format!("{ip}.23"),
        format!("{ip6}:1"),
        format!("{ip6}:2"),
        format!("zoe{mail}.net"),
        format!("leo{mail}.net"),
        String::new(),
        format!("/home/{}", "zoe"),
        format!("/Users/{}", "leo"),
        // After one that does not count.
        format!("192.168.1.4 {ip}.24"),
        format!("me@example.org zoe{mail}.net"),
        format!("fe80::1 {ip6}:3"),
        // None of these is one.
        format!("{ip}.21.4 {ip}.256 {ip}.21a {ip}.21-b {ip}.1000 x{ip}.21 1.{ip}.21"),
        format!("{ip6}:1::2 {ip6}:xyz {ip6}:12345 {ip6}1:2:3:4:5"),
        format!("zoe{mail}.net5 zoe{mail}.net_a zoe{mail}.net@b"),
    ];
    group.make("a", "a", &(lines.join("\n") + "\n"));
    let leaks = group.look("a", false);
    let (ip, mail, home) = (
        "public IP address",
        "e-mail address",
        "home directory of someone",
    );
    let expected = [
        (1, ip),
        (2, ip),
        (3, ip),
        (4, ip),
        (5, ip),
        (6, mail),
        (7, mail),
        (9, home),
        (10, home),
        (11, ip),
        (12, mail),
        (13, ip),
    ];
    assert_eq!(
        found(&leaks),
        expected.map(|(line, kind)| ("a", line, kind))
    );
}

#[test]
fn what_betterleaks_does_not_read_is_said() {
    let Some(mut group) = Group::with_betterleaks() else {
        return;
    };
    let key = a_key();
    // One for each of its patterns at least, and others it is easy to get
    // wrong. None is unusual, but for documents and programs.
    let passed_over = [
        ".mvn/wrapper/MavenWrapperDownloader.java",
        "Database.refactorlog",
        "Pipfile.lock",
        "a.tiff",
        "app.gem",
        "b/.gitleaks.toml",
        "bootstrap.min.js.map",
        "bun.lockb",
        "env/lib/x.py",
        "font.WOFF2",
        "go.sum",
        "go.work.sum",
        "gradle/verification-metadata.xml",
        "gradlew.bat",
        "javascript.json",
        "lib/python3.12/x.py",
        "lib64/python3.12/x.py",
        "logo.SVG",
        "mvnw",
        "my-go.sum",
        "node_modules/x/y.js",
        "package-lock.json",
        "python/3.12/lib/x.py",
        "sub/VENV/Lib/x.py",
        "v/venv/lib64",
        "vendor/bundle/x.rb",
        "vendor/github.com/x/y.go",
        "vendor/golang.org/x/net/y.go",
        "vendor/modules.txt",
        "web/bower_components/x.txt",
        "web/jquery-3.min.js",
        "x-1.0.dist-info/RECORD",
        "x/gradle.lockfile",
        "yarn.lock",
    ];
    for (at, names) in passed_over.chunks(20).enumerate() {
        let files: Vec<(&str, &str)> = names.iter().map(|file| (*file, &*key)).collect();
        let worktree = format!("passed-{at}");
        group.make_all(&worktree, &files);
        let leaks = group.look(&worktree, false);
        // It is what makes these the right names.
        assert_eq!(found(&leaks), []);
        assert_eq!(
            (&*leaks.unread, leaks.more_unread),
            (
                &names.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>()[..],
                0
            )
        );
        assert_eq!(leaks.unusual, 0);
    }

    // What somebody could expect to be read comes first.
    let binary = format!("\0{key}");
    let files = [
        ("a.PDF", &*key),
        ("a.ico", &*binary),
        ("a.png", &*binary),
        ("notes", &*binary),
    ];
    group.make_all("a", &files);
    let leaks = group.look("a", false);
    assert_eq!(found(&leaks), []);
    assert_eq!(leaks.unread, ["a.PDF", "notes", "a.ico", "a.png"]);
    assert_eq!(leaks.unusual, 2);

    // Those are read.
    let read = [
        ".env/lib/a.py",
        ".venv/lib/a.py",
        "Cargo.lock",
        "Go.sum",
        "Yarn.lock",
        "env/x",
        "jquery_x.js",
        "src/bin.rs",
        "vendor/x.c",
        "x.sum",
    ];
    let files = read.map(|file| (file, &*key));
    group.make_all("b", &files);
    let leaks = group.look("b", false);
    assert_eq!(found(&leaks), read.map(|file| (file, 1, "github pat")));
    assert_eq!(leaks.unread, Vec::<String>::new());

    // So is one whose attributes say that git does not show it.
    group.make_all("d", &[("x.csv", &key), (".gitattributes", "*.csv -diff\n")]);
    let leaks = group.look("d", false);
    assert_eq!(found(&leaks), [("x.csv", 1, "github pat")]);
    assert_eq!(leaks.unread, Vec::<String>::new());

    // More than can be told are counted.
    let many: Vec<String> = (0..25).map(|at| format!("{at:02}.png")).collect();
    let files: Vec<_> = many.iter().map(|file| (&**file, "x")).collect();
    group.make_all("c", &files);
    let leaks = group.look("c", false);
    assert_eq!((leaks.unread.len(), leaks.more_unread), (20, 5));
    assert_eq!(leaks.unusual, 0);
}

#[test]
fn what_a_merge_adds_is_told_by_its_right_name() {
    let Some(mut group) = Group::with_betterleaks() else {
        return;
    };
    // Betterleaks gives another name to a file that conflicted, which is
    // also that of a file that is there.
    let home = format!("cd /home/{}app\n", "zoe/");
    group.make_all("a", &[("notes", "one\n"), ("b/other", &home)]);
    let path = group.directory.worktree("app", "a");
    std::fs::write(group.app.join("notes"), "two\n").expect("write a file");
    git(&group.app, &["add", "."]);
    git(&group.app, &["commit", "--quiet", "-m", "two"]);
    let merge = std::process::Command::new("git")
        .arg("-C")
        .arg(&path)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
        .args(["merge", "--quiet", "main"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    assert_eq!(merge.expect("run git").status.code(), Some(1));
    std::fs::write(path.join("notes"), &home).expect("write a file");
    git(&path, &["commit", "--quiet", "--all", "-m", "merged"]);
    let kind = "home directory of someone";
    let leaks = group.look("a", false);
    assert_eq!(found(&leaks), [("b/other", 1, kind), ("notes", 1, kind)]);
}

#[test]
fn betterleaks_finds_what_a_merge_adds() {
    let Some(mut group) = Group::with_betterleaks() else {
        return;
    };
    // Made up here, so that this file has none of them.
    let (mail, home, address) = ("zoe@posteo", "zoe/", "51.15.7");
    let lines = [
        format!("mail = {mail}.net"),
        format!("cd /home/{home}app"),
        format!("ssh {address}.21"),
        "ssh 192.168.1.4 and 203.0.113.9".to_owned(),
        a_key().trim_end().to_owned(),
        "cd /home/user/app, me@example.org".to_owned(),
    ];
    group.make("a", "a", &lines.join("\n"));
    let leaks = group.look("a", false);
    assert_eq!(leaks.trouble, "");
    assert_eq!(leaks.looked, Looked::WithBetterleaks);
    assert_eq!(
        found(&leaks),
        [
            ("a", 1, "e-mail address"),
            ("a", 2, "home directory of someone"),
            ("a", 3, "public IP address"),
            ("a", 5, "github pat"),
        ]
    );

    // The user has it pass over a kind everywhere, in the way of Betterleaks.
    let rules = "[extend]\nuseDefault = true\n[allowlist]\npaths = ['''^a$''']\n";
    std::fs::write(group.app.join(".betterleaks.toml"), rules).expect("write a file");
    let leaks = group.look("a", false);
    assert_eq!((found(&leaks), leaks.trouble.as_str()), (vec![], ""));
    // So that nothing found is not taken for more than it is.
    assert_eq!(leaks.rules, [".betterleaks.toml"]);
    assert_eq!(leaks.left_out, 4);

    // Rules that leave nothing out of this are not worth a word.
    let rules = rules.replace("^a$", "^other$");
    std::fs::write(group.app.join(".betterleaks.toml"), rules).expect("write a file");
    let leaks = group.look("a", false);
    assert_eq!((leaks.found.len(), leaks.left_out), (4, 0));

    // Its own message has colors, whatever it is asked for.
    std::fs::write(group.app.join(".betterleaks.toml"), "[[rules]\n").expect("write a file");
    let trouble = group.look("a", false).trouble;
    assert!(trouble.contains("Betterleaks could not look"), "{trouble}");
    assert!(!trouble.contains("[0m") && !trouble.contains('\u{1b}'));
}

/// Has git's traces of a worktree look as if nothing moved there for an hour.
fn leave_alone(worktree: &Path) {
    let own = git(worktree, &["rev-parse", "--absolute-git-dir"]);
    let an_hour_ago = std::time::SystemTime::now() - Duration::from_hours(1);
    let files = git(worktree, &["ls-files", "--others", "--modified"]);
    let changed = files.lines().map(|file| worktree.join(file));
    let of_git = ["logs/HEAD", "index"].map(|name| Path::new(&own).join(name));
    for file in of_git.into_iter().chain(changed) {
        std::fs::File::open(&file)
            .and_then(|file| file.set_modified(an_hour_ago))
            .expect("the date is set");
    }
}

fn remains_of(client: &mut TestClient, name: &str) -> Option<Remains> {
    let listed = client.worktrees("app");
    let found = listed.into_iter().find(|worktree| worktree.name == name);
    found.expect("the worktree is listed").remains
}

/// A worktree made with git itself, as somebody who works without Gypaete
/// does, with a branch of its name.
fn add_by_hand(app: &Path, name: &str) -> PathBuf {
    let path = app.with_file_name(name);
    let at = text(&path);
    git(app, &["worktree", "add", "--quiet", "-b", name, &at]);
    path
}

fn commit_by_hand(worktree: &Path, file: &str) {
    std::fs::write(worktree.join(file), "work\n").expect("write a file");
    git(worktree, &["add", file]);
    git(worktree, &["commit", "--quiet", "--message", file]);
}

fn removal_of(name: &str, head: &str) -> ClientRequest {
    ClientRequest::RemoveWorktree {
        repository: "app".to_owned(),
        name: name.to_owned(),
        force: false,
        close: Vec::new(),
        delete_branch: true,
        finished_at: head.to_owned(),
    }
}

#[test]
fn work_that_was_merged_with_git_is_finished_and_a_new_worktree_is_not() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");

    // Nothing was done there, even once it took in what main has.
    let fresh = add_by_hand(&app, "fresh");
    leave_alone(&fresh);
    assert_eq!(remains_of(&mut client, "fresh"), None);
    commit_by_hand(&app, "on-main");
    git(&fresh, &["merge", "--quiet", "--ff-only", "main"]);
    leave_alone(&fresh);
    assert_eq!(remains_of(&mut client, "fresh"), None);

    // Work that is not merged is left unfinished, then it is merged.
    let fix = add_by_hand(&app, "fix");
    commit_by_hand(&fix, "fixed");
    std::fs::write(fix.join("notes"), "more\n").expect("write a file");
    let left = remains_of(&mut client, "fix").expect("something is left");
    assert_eq!((left.commits, left.files), (1, 1));
    assert!(left.lately, "it was just written");
    leave_alone(&fix);
    let left = remains_of(&mut client, "fix").expect("something is left");
    assert!(!left.lately && !left.is_finished(), "{left:?}");
    assert!(left.programs.is_empty(), "{left:?}");

    std::fs::remove_file(fix.join("notes")).expect("removed");
    for how in ["--no-ff", "--ff"] {
        git(&app, &["merge", "--quiet", "--no-edit", how, "fix"]);
        leave_alone(&fix);
        let left = remains_of(&mut client, "fix").expect("it is finished");
        assert!(left.is_finished() && !left.lately, "{how}: {left:?}");
    }

    // What was made there and thrown away is not in main: nothing is said.
    let lost = add_by_hand(&app, "lost");
    commit_by_hand(&lost, "tried");
    git(&lost, &["reset", "--quiet", "--hard", "main"]);
    leave_alone(&lost);
    assert_eq!(remains_of(&mut client, "lost"), None);

    // One that is locked is not told of either.
    git(&app, &["worktree", "lock", &text(&fix)]);
    assert_eq!(remains_of(&mut client, "fix"), None);
}

#[test]
fn a_finished_worktree_is_only_removed_while_nobody_is_seen_there() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let app = directory.repository("app");
    client.add_repository(&app, "").expect("added");
    let fix = add_by_hand(&app, "fix");
    commit_by_hand(&fix, "fixed");
    let head = git(&fix, &["rev-parse", "HEAD"]);
    leave_alone(&fix);
    let refused = |client: &mut TestClient, head: &str, why: &str| {
        let refusal = client.expect_error(removal_of("fix", head));
        assert!(refusal.message.contains(why), "{refusal:?}");
        assert!(fix.exists());
    };
    refused(&mut client, &head, "commits that are not merged");
    git(&app, &["merge", "--quiet", "fix"]);
    refused(&mut client, "1090fda", "another commit");

    // A program of somebody else, which is not a child of the daemon: that
    // one leaves out what it runs itself.
    let script = "cd \"$0\" && { sleep 600 >/dev/null 2>&1 & echo $!; }";
    let started = Command::new("sh").args(["-c", script]).arg(&fix).output();
    let started = started.expect("a program is started").stdout;
    let pid = String::from_utf8_lossy(&started).trim().to_owned();
    let left = remains_of(&mut client, "fix").expect("it is finished");
    let names: Vec<&str> = left.programs.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["sleep"]);
    refused(&mut client, &head, "sleep runs there");
    let killed = Command::new("kill").arg(&pid).status();
    assert!(killed.expect("kill runs").success());
    let deadline = Instant::now() + PATIENCE;
    while !remains_of(&mut client, "fix").is_some_and(|left| left.programs.is_empty()) {
        assert!(Instant::now() < deadline, "the program did not end");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Something changed since it was listed.
    std::fs::write(fix.join("notes"), "more\n").expect("write a file");
    refused(&mut client, &head, "work that is not committed");
    std::fs::remove_file(fix.join("notes")).expect("removed");
    let index = git(&fix, &["rev-parse", "--absolute-git-dir"]) + "/index";
    std::fs::File::open(index)
        .and_then(|index| index.set_modified(std::time::SystemTime::now()))
        .expect("the date is set");
    refused(&mut client, &head, "changed there a moment ago");

    leave_alone(&fix);
    client.expect_ok(removal_of("fix", &head));
    assert!(!fix.exists());
    assert_eq!(git(&app, &["branch", "--list", "fix"]), "");
}

/// A program that speaks as Claude Code does without its terminal, and shows
/// what it was started with in one. Its answer says what it was told.
const FAKE_TALKER: &str = r#"#!/bin/sh
case " $* " in
    *" --print "*) ;;
    *) printf '%s\r\n' "args: $*"; exec cat ;;
esac
while read -r line; do
    case $line in
        *'"initialize"'*)
            echo '{"type":"control_response","response":{"request_id":"gypaete-1","response":{}}}'
            ;;
        *'"type":"user"'*)
            uuid=${line##*'"uuid":"'}
            uuid=${uuid%%'"'*}
            said=${line##*'"content":"'}
            said=${said%%'"'*}
            echo '{"type":"command_lifecycle","command_uuid":"'$uuid'","state":"started"}'
            echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Heard: '"$said"'"}]}}'
            echo '{"type":"result","num_turns":1,"is_error":false}'
            ;;
    esac
done
"#;

impl TestDir {
    fn fake_talker(&self) -> String {
        let path = self.0.path().join("bin").join("claude");
        text(&write_program(&path, FAKE_TALKER))
    }
}

/// What starts `program` as a conversation in `directory`.
fn to_talk(program: &str, directory: &Path, args: &[&str]) -> CreateSession {
    CreateSession {
        program: program.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: text(directory),
        size: GridSize::new(200, 6),
        conversation: true,
        trusted: true,
        ..CreateSession::default()
    }
}

impl TestClient {
    fn converse(
        &mut self,
        session: &SessionId,
        request: ConversationRequest,
    ) -> Result<ConversationReply, ErrorReply> {
        let request = ClientRequest::Conversation {
            session: session.clone(),
            request,
        };
        match self.request(request) {
            ServerReply::Conversation(reply) => Ok(reply),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    /// The words of both sides, once the last of them are `last`.
    fn words_until(&mut self, session: &SessionId, last: &str) -> Vec<String> {
        let (mut run, mut seen) = (0, 0);
        let mut known: Vec<Entry> = Vec::new();
        let deadline = Instant::now() + PATIENCE;
        loop {
            assert!(Instant::now() < deadline, "never said: {last}; {known:?}");
            let next = ConversationRequest::Next { run, seen };
            let update = match self.converse(session, next) {
                Ok(ConversationReply::Update(update)) => update,
                other => panic!("expected what is new, got {other:?}"),
            };
            if update.whole {
                known.clear();
            }
            (run, seen) = (update.run, update.number);
            for entry in update.entries {
                known.retain(|one| one.id != entry.id);
                known.push(entry);
            }
            known.sort_by_key(|entry| entry.id);
            let words = known.iter().filter_map(|entry| match &entry.what {
                EntryKind::Said(said) => Some(format!("> {}", said.text)),
                EntryKind::Words { text, .. } => Some(text.clone()),
                EntryKind::Notice { kind, .. } => Some(format!("{kind:?}")),
                _ => None,
            });
            let words: Vec<String> = words.collect();
            if words.last().is_some_and(|said| said == last) {
                return words;
            }
        }
    }

    fn say(&mut self, session: &SessionId, words: &str) {
        let say = ConversationRequest::Say(Say {
            key: words.to_owned(),
            text: words.to_owned(),
            pictures: Vec::new(),
        });
        assert_eq!(self.converse(session, say), Ok(ConversationReply::Ok));
    }

    fn switch(&mut self, session: &SessionId, conversation: bool) -> Result<SessionInfo, String> {
        let switch = SwitchSession {
            conversation,
            start: StartSession {
                size: GridSize::new(200, 6),
                ..StartSession::default()
            },
            trusted: false,
        };
        let session = session.clone();
        match self.request(ClientRequest::SwitchSession { session, switch }) {
            ServerReply::Session(session) => Ok(*session),
            ServerReply::Error(error) => Err(error.message),
            other => panic!("expected the session, got {other:?}"),
        }
    }
}

#[test]
fn a_conversation_goes_on_after_its_host_and_its_daemon() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let program = directory.fake_talker();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let create = to_talk(&program, Path::new("/"), &["Hello there"]);
    let session = client.try_create(create).expect("it starts");
    assert!(session.conversation);
    let id = session.id;
    client.attach(&id);
    let first = ["> Hello there", "Heard: Hello there"];
    assert_eq!(client.words_until(&id, first[1]), first);
    client.report(&id, AgentEvent::new(AgentEventKind::TurnEnded));
    client.status(&id, Status::Done);

    // What Gypaete tells an agent is said in the conversation.
    client.expect_ok(ClientRequest::TellAgent {
        session: id.clone(),
        words: "Rename it".to_owned(),
        besides: String::new(),
    });
    let words = client.words_until(&id, "Heard: Rename it");
    assert_eq!(words.len(), 4, "{words:?}");

    // A terminal has no conversation to ask for.
    let plain = client.create("cat").id;
    let next = ConversationRequest::Next { run: 0, seen: 0 };
    assert!(client.converse(&plain, next).is_err());

    drop(client);
    directory.stop_everything(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    let started = client.start_again(&id).expect("it starts again");
    assert!(started.conversation);
    client.attach(&id);
    client.say(&id, "Again");
    let words = client.words_until(&id, "Heard: Again");
    assert_eq!(
        words[..4].last().map(String::as_str),
        Some("Heard: Rename it")
    );
    // Its first request is not made twice.
    let hellos = words.iter().filter(|said| *said == "> Hello there").count();
    assert_eq!(hellos, 1, "{words:?}");
}

#[test]
fn an_agent_goes_from_its_terminal_to_a_conversation_and_back() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let program = directory.fake_talker();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let id = client
        .create_agent(&program, &["--model", "opus", "Hello"], "")
        .expect("it starts")
        .id;
    client.screen(&id, |screen| screen.row_text(0).starts_with("args: "));
    let turn = |kind| AgentEvent::new(kind).conversation("bd1928a8");
    client.report(&id, turn(AgentEventKind::TurnStarted));
    client.status(&id, Status::Working);
    // What it is at would be lost.
    let refused = client.switch(&id, true).expect_err("it is at work");
    assert!(refused.contains("at work"), "{refused}");
    client.report(&id, turn(AgentEventKind::TurnEnded));
    client.status(&id, Status::Done);
    // Nobody said that its files can be trusted: it stays as it is.
    let refused = client.switch(&id, true).expect_err("nobody said so");
    assert!(refused.contains("trusted"), "{refused}");
    assert!(client.list().iter().all(|info| !info.stopped));

    let other = client.try_create(to_talk(&program, Path::new("/"), &[]));
    let other = other.expect("it starts").id;
    let switched = client.switch(&id, true).expect("it goes on");
    assert!(switched.conversation && !switched.stopped);
    client.attach(&id);
    client.say(&id, "Go on");
    let words = client.words_until(&id, "Heard: Go on");
    assert_eq!(words, ["InTerminal", "> Go on", "Heard: Go on"]);

    let switched = client.switch(&id, false).expect("it goes back");
    assert!(!switched.conversation);
    let screen = client.screen(&id, |screen| screen.text().contains("--resume bd1928a8"));
    assert!(!screen.text().contains("--print"));

    // Nothing was said in the other one: there is nothing to go on with,
    // and it starts at once all the same.
    client.switch(&other, false).expect("it goes on");
    let screen = client.screen(&other, |screen| screen.text().contains("args: "));
    assert!(!screen.text().contains("--resume"));
}

#[test]
fn a_conversation_asks_whether_the_files_can_be_trusted_once_for_a_repository() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let program = directory.fake_talker();
    let repository = directory.repository("app");
    let mut client = directory.client();
    client
        .add_repository(&repository, "app")
        .expect("it is added");
    let untrusted = |worktree: Option<&str>| CreateSession {
        trusted: false,
        worktree: worktree.map(|name| branch("app", name)),
        ..to_talk(&program, &repository, &[])
    };
    let refused = client.try_create(untrusted(None));
    let refused = refused.expect_err("nobody said so");
    assert_eq!(refused.code, ErrorCode::NotTrusted);
    assert!(client.list().is_empty());
    // Nor is a worktree made for nothing.
    let refused = client.try_create(untrusted(Some("fix")));
    assert_eq!(
        refused.expect_err("nobody said so").code,
        ErrorCode::NotTrusted
    );
    assert_eq!(client.worktrees("app").len(), 1);

    let trusted = to_talk(&program, &repository, &[]);
    client.try_create(trusted).expect("it starts");
    let in_worktree = client.try_create(untrusted(Some("fix")));
    assert_eq!(in_worktree.expect("it starts").worktree, "fix");

    // Only an agent that can be talked to without its terminal is.
    let codex = directory.fake_agent_named("codex");
    let refused = client.try_create(to_talk(&codex, &repository, &[]));
    assert_eq!(refused.expect_err("it cannot").code, ErrorCode::Invalid);
}

#[test]
fn an_agent_is_started_on_a_message_with_what_the_user_chose() {
    let directory = TestDir::new();
    let app = directory.repository("app");
    let _daemon = directory.start();
    let mut client = directory.client();
    client.add_repository(&app, "").expect("added");
    let claude = text(&write_program(
        &directory.0.path().join("bin").join("claude"),
        FAKE_CLAUDE,
    ));
    let chosen = |model: &str, args: &[&str]| CreateSession {
        program: claude.clone(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
        cwd: "/".to_owned(),
        size: GridSize::new(80, 8),
        worktree: Some(branch("app", "fix")),
        choice: Some(AgentChoice {
            agent: "claude".to_owned(),
            model: model.to_owned(),
            effort: "low".to_owned(),
        }),
        ..CreateSession::default()
    };
    // Neither an option in the place of a model, nor more than a message.
    for (model, args) in [("--help", &["Fix it"][..]), ("haiku", &["--a", "Fix it"])] {
        let refusal = client.expect_error(ClientRequest::CreateSession(chosen(model, args)));
        assert_eq!(refusal.code, ErrorCode::Invalid);
    }
    let session = client
        .try_create(chosen("haiku", &["--fix it"]))
        .expect("the agent starts");
    assert_eq!(session.worktree, "fix");
    let expected = ["--model", "haiku", "--effort", "low", "--", "--fix it"];
    assert!(
        session.args.ends_with(&expected.map(str::to_owned)),
        "{:?}",
        session.args
    );
}

// ---------------------------------------------------------- Auto-mode (ADR 0070)

/// A repository with topics, whose check is the script it is given, and a
/// client that lets auto-mode go through them.
struct Topics {
    client: TestClient,
    app: PathBuf,
    daemon: Daemon,
    directory: TestDir,
}

impl Topics {
    fn new(names: &[&str], check: &str, agent: &str) -> Self {
        let directory = TestDir::new();
        let app = directory.repository("app");
        git(&app, &["config", "user.name", "Someone"]);
        git(&app, &["config", "user.email", "someone@example.invalid"]);
        write_program(
            &app.join(".gypaete/check"),
            &format!("#!/bin/sh\n{check}\n"),
        );
        for name in names {
            let text = format!(
                "# Topic {name}\n\n- Stage: development\n\nWhat it is for.\n\n## Steps\n\n- [ ] \
                 Do it\n"
            );
            let file = app.join(format!(".gypaete/topics/{name}.md"));
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
            std::fs::write(file, text).expect("write a topic");
        }
        git(&app, &["add", "."]);
        git(&app, &["commit", "--quiet", "--message", "topics"]);
        write_program(&directory.0.path().join("bin/claude"), agent);
        let daemon = directory.start();
        let mut client = directory.client();
        client.add_repository(&app, "").expect("added");
        client.expect_ok(ClientRequest::Subscribe);
        Self {
            client,
            app,
            daemon,
            directory,
        }
    }

    fn asked(request: AutoRequest) -> ClientRequest {
        ClientRequest::Auto {
            repository: "app".to_owned(),
            request,
        }
    }

    fn begin(&self, topics: &[&str], keep_going: bool) -> ClientRequest {
        let bin = self.directory.0.path().join("bin");
        let path = std::env::var("PATH").expect("a PATH");
        Self::asked(AutoRequest::Begin(BeginAuto {
            topics: topics.iter().map(|name| (*name).to_owned()).collect(),
            choice: AgentChoice {
                agent: "claude".to_owned(),
                ..AgentChoice::default()
            },
            keep_going,
            start: StartSession {
                env: vec![("PATH".to_owned(), format!("{}:{path}", bin.display()))],
                ..start()
            },
        }))
    }

    /// The next session that starts and that this is true of.
    fn session(&mut self, is_it: impl Fn(&SessionInfo) -> bool) -> SessionInfo {
        let event = self
            .client
            .event(|event| matches!(event, ServerEvent::SessionAdded(session) if is_it(session)));
        let ServerEvent::SessionAdded(session) = event else {
            unreachable!("only those are waited for");
        };
        *session
    }

    /// Says what each topic would change, as the agent that is asked does.
    fn foresee(&mut self, topics: &[(&str, &[&str])]) {
        let foresees = self.session(|session| session.worktree.is_empty());
        assert_eq!(foresees.name, "Foresees");
        self.client
            .report(&foresees.id, AgentEvent::new(AgentEventKind::TurnStarted));
        let topics = topics.iter().map(|(name, files)| ForeseenTopic {
            name: (*name).to_owned(),
            files: Some(files.iter().map(|file| (*file).to_owned()).collect()),
        });
        let reply = self.client.request(ClientRequest::Foreseen {
            session: foresees.id.clone(),
            topics: topics.collect(),
        });
        assert!(matches!(reply, ServerReply::Note(_)), "{reply:?}");
        self.client
            .report(&foresees.id, AgentEvent::new(AgentEventKind::TurnEnded));
        // It is not needed any more.
        self.client
            .event(|event| *event == ServerEvent::SessionRemoved(foresees.id.clone()));
    }

    /// Asks which of these should merge without a conflict.
    fn ask_which_go_together(&self, topics: &[&str], mark: u64) -> ClientRequest {
        let ClientRequest::Auto {
            request: AutoRequest::Begin(begin),
            ..
        } = self.begin(topics, false)
        else {
            unreachable!()
        };
        Self::asked(AutoRequest::Foresee(ForeseeTopics {
            topics: begin.topics,
            start: begin.start,
            mark,
        }))
    }

    /// What is foreseen, once it is said.
    fn foresight(&mut self, mark: u64) -> Foresight {
        loop {
            let told = self.told().foresight;
            if let Some(told) = told.filter(|told| told.marks.contains(&mark) && !told.looking) {
                return told;
            }
            self.client
                .event(|event| *event == ServerEvent::WorktreesChanged);
        }
    }

    /// The session of the agent that was started on a topic, at work.
    fn agent_of(&mut self, topic: &str) -> SessionId {
        let agent = self.session(|session| session.worktree == topic && !session.is_reviewer());
        self.client
            .report(&agent.id, AgentEvent::new(AgentEventKind::TurnStarted));
        agent.id
    }

    /// Has the agent of a topic change this file, and the one of its topic if
    /// it is to follow, and say that it is ready.
    fn work(&mut self, topic: &str, agent: &SessionId, file: &str, follows: bool) {
        let path = self.directory.worktree("app", topic);
        std::fs::write(path.join(file), format!("{topic}\n")).expect("write a file");
        if follows {
            let of_it = path.join(format!(".gypaete/topics/{topic}.md"));
            let text = std::fs::read_to_string(&of_it).expect("its topic");
            std::fs::write(&of_it, text.replace("[ ]", "[x]")).expect("write its topic");
        }
        git(&path, &["add", "."]);
        git(&path, &["commit", "--quiet", "--message", topic]);
        let reply = self.client.request(ClientRequest::MarkReady {
            directory: text(&path),
            summary: "it works".to_owned(),
            session: Some(agent.clone()),
            answers: Vec::new(),
            card: Card::default(),
        });
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
        self.client
            .report(agent, AgentEvent::new(AgentEventKind::TurnEnded));
    }

    fn review(&mut self, topic: &str) {
        let reviewer = self.session(|session| session.worktree == topic && session.is_reviewer());
        let reply = self.client.request(ClientRequest::Reviewed {
            session: reviewer.id,
            verdict: verdict(false),
        });
        assert!(matches!(reply, ServerReply::Note(_)), "{reply:?}");
    }

    fn told(&mut self) -> Auto {
        let worktrees = self.client.worktrees("app");
        let main = worktrees.into_iter().find(|one| one.name.is_empty());
        main.and_then(|main| main.auto)
            .expect("it has an auto-mode")
    }

    fn wait_for(&mut self, is_it: impl Fn(&AutoRun) -> bool) -> AutoRun {
        loop {
            if let Some(run) = self.told().run.filter(|run| is_it(run)) {
                return run;
            }
            self.client
                .event(|event| *event == ServerEvent::WorktreesChanged);
        }
    }

    /// Each topic that was started, and where it is.
    fn states(run: &AutoRun) -> Vec<(&str, AutoState)> {
        let topics = run.topics.iter();
        topics
            .map(|topic| (topic.name.as_str(), topic.state))
            .collect()
    }

    fn is_in_main(&self, file: &str) -> bool {
        self.app.join(file).exists()
    }
}

/// The topics that are of the set that should merge without a conflict.
fn together(foresight: &Foresight) -> Vec<&str> {
    let all = foresight.topics.iter().filter(|topic| topic.together);
    all.map(|topic| topic.name.as_str()).collect()
}

#[test]
fn what_should_merge_without_a_conflict_is_said_of_topics_that_the_user_starts() {
    let mut topics = Topics::new(&["one", "two", "three"], "exit 0", FAKE_AGENT);
    // Nothing is merged by it: it needs no check.
    std::fs::remove_file(topics.app.join(".gypaete/check")).expect("removed");
    let none = topics.ask_which_go_together(&[], 1);
    topics.client.expect_error(none);
    assert_eq!(topics.told().foresight, None);
    let all = ["one", "two", "three"];
    let ask = topics.ask_which_go_together(&all, 1);
    topics.client.expect_ok(ask);
    topics.foresee(&[("one", &["a.rs"]), ("two", &["a.rs"]), ("three", &["b.rs"])]);
    let told = topics.foresight(1);
    assert_eq!(together(&told), ["one", "three"]);
    assert_eq!(told.topics[1].shares_with, ["one"]);
    assert_eq!(topics.told().run, None);

    // It is asked of no agent again, and no more are in the set than the user
    // wants at once.
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::SetMost(1)));
    let ask = topics.ask_which_go_together(&all, 2);
    topics.client.expect_ok(ask);
    assert_eq!(together(&topics.foresight(2)), ["one"]);
    // Nothing was started on a topic.
    assert_eq!(topics.client.worktrees("app").len(), 1);

    // Once main moved, it is.
    git(&topics.app, &["rm", "--quiet", ".gypaete/check"]);
    git(&topics.app, &["commit", "--quiet", "--message", "moved"]);
    let ask = topics.ask_which_go_together(&all, 3);
    topics.client.expect_ok(ask);
    topics.foresee(&[("one", &["a.rs"]), ("two", &["b.rs"]), ("three", &["a.rs"])]);
    let told = topics.foresight(3);
    assert_eq!(told.topics[0].shares_with, ["three"]);
}

#[test]
fn an_agent_that_does_not_say_what_goes_together_is_not_waited_for() {
    let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
    let ask = topics.ask_which_go_together(&["one", "two"], 1);
    topics.client.expect_ok(ask);
    let foresees = topics.session(|session| session.name == "Foresees");
    for kind in [AgentEventKind::TurnStarted, AgentEventKind::TurnEnded] {
        topics.client.report(&foresees.id, AgentEvent::new(kind));
    }
    let told = topics.foresight(1);
    assert!(told.failure.contains("without saying"), "{}", told.failure);
    assert!(told.topics.is_empty());
    // One whose session is closed by the user.
    let ask = topics.ask_which_go_together(&["one", "two"], 2);
    topics.client.expect_ok(ask);
    let foresees = topics.session(|session| session.name == "Foresees");
    topics
        .client
        .expect_ok(ClientRequest::CloseSession(foresees.id));
    let told = topics.foresight(2);
    assert!(told.failure.contains("was stopped"), "{}", told.failure);
}

#[test]
fn auto_mode_goes_batch_after_batch_until_nothing_can_start() {
    let mut topics = Topics::new(&["one", "two", "three"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one", "two", "three", "nothing"], true);
    topics.client.expect_ok(begin);
    // Another one cannot begin there.
    let again = topics.begin(&["one"], false);
    topics.client.expect_error(again);
    topics.foresee(&[("one", &["a.rs"]), ("two", &["a.rs"]), ("three", &["b.rs"])]);
    // Two of them change the same file: one goes, with the third.
    let (one, three) = (topics.agent_of("one"), topics.agent_of("three"));
    let run = topics.wait_for(|run| {
        run.topics
            .iter()
            .filter(|one| !one.worktree.is_empty())
            .count()
            == 2
    });
    assert_eq!(run.step, AutoStep::Working);
    assert_eq!(
        Topics::states(&run),
        [
            ("one", AutoState::Working),
            ("three", AutoState::Working),
            ("two", AutoState::Later),
        ]
    );
    topics.work("one", &one, "a.rs", true);
    topics.review("one");
    // It does not go before the other one is done.
    topics.wait_for(|run| run.topics[0].state == AutoState::Ready);
    assert!(!topics.is_in_main("a.rs"));
    topics.work("three", &three, "b.rs", true);
    topics.review("three");
    let merged = topics
        .client
        .event(|event| matches!(event, ServerEvent::MergedTogether(_)));
    let ServerEvent::MergedTogether(merged) = merged else {
        unreachable!()
    };
    assert_eq!(merged.names, ["one", "three"]);
    assert!(merged.left.is_empty(), "{:?}", merged.left);
    // Then the one that is left, alone: nobody has to foresee anything.
    let two = topics.agent_of("two");
    assert!(topics.is_in_main("a.rs") && topics.is_in_main("b.rs"));
    let run = topics.wait_for(|run| run.topics.iter().any(|one| one.worktree == "two"));
    assert_eq!(run.batch, 2);
    topics.work("two", &two, "c.rs", true);
    topics.review("two");
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(run.words.starts_with("3 topics merged"), "{}", run.words);
    assert!(topics.is_in_main("c.rs"));
    let names: Vec<String> = (topics.client.worktrees("app").into_iter())
        .map(|worktree| worktree.name)
        .collect();
    assert_eq!(names, [""]);
    topics.client.expect_ok(Topics::asked(AutoRequest::Dismiss));
    assert_eq!(topics.told().run, None);
}

#[test]
fn a_topic_that_waits_for_the_user_holds_no_other_back() {
    let mut topics = Topics::new(&["one", "two", "three"], "exit 0", FAKE_AGENT);
    // No more than the user wants.
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::SetMost(2)));
    for most in [0, 10] {
        topics
            .client
            .expect_error(Topics::asked(AutoRequest::SetMost(most)));
    }
    assert_eq!(topics.told().most, 2);
    let begin = topics.begin(&["one", "two", "three"], false);
    topics.client.expect_ok(begin);
    topics.foresee(&[("one", &["a"]), ("two", &["b"]), ("three", &["c"])]);
    let (one, two) = (topics.agent_of("one"), topics.agent_of("two"));
    topics
        .client
        .report(&two, AgentEvent::new(AgentEventKind::Blocked));
    topics.work("one", &one, "a", true);
    topics.review("one");
    topics
        .client
        .event(|event| matches!(event, ServerEvent::MergedTogether(_)));
    let run = topics.wait_for(|run| run.topics[0].state == AutoState::Merged);
    assert_eq!(run.topics[1].state, AutoState::NeedsYou);
    assert!(topics.is_in_main("a"));
    // It is still of the batch: once the user answered, it goes too.
    // Its agent takes in what was merged meanwhile, as it is told to.
    let path = topics.directory.worktree("app", "two");
    git(&path, &["merge", "--quiet", "main"]);
    topics
        .client
        .report(&two, AgentEvent::new(AgentEventKind::TurnStarted));
    topics.work("two", &two, "b", true);
    topics.review("two");
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert_eq!(
        Topics::states(&run),
        [
            ("one", AutoState::Merged),
            ("two", AutoState::Merged),
            ("three", AutoState::Later),
        ]
    );
}

#[test]
fn what_was_proposed_for_a_topic_goes_away_when_auto_mode_starts_it() {
    let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
    let claude = text(&topics.directory.0.path().join("bin/claude"));
    let here = agent_on(&mut topics.client, &claude, "here", "");
    for name in ["one", "two"] {
        topics.client.expect_ok(propose_for(&here, name, "", false));
    }
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    topics.agent_of("one");
    taken_until(&mut topics.client, &here, |it| it == [("two", "")]);
}

#[test]
fn what_guards_the_merges_stays_for_the_user() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one"], true);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    topics.work("one", &one, "AGENTS.md", true);
    topics.review("one");
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert_eq!(Topics::states(&run), [("one", AutoState::LeftOut)]);
    assert!(run.topics[0].words.contains("AGENTS.md"), "{run:?}");
    assert!(run.words.contains("nothing of the last batch"), "{run:?}");
    assert!(!topics.is_in_main("AGENTS.md"));
}

#[test]
fn an_agent_that_left_its_topic_as_it_was_is_told_once() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_CLAUDE);
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    topics.work("one", &one, "a", false);
    topics.review("one");
    let asked = topics.directory.worktree("app", "one.asked");
    let deadline = Instant::now() + PATIENCE;
    let told = loop {
        let told = std::fs::read_to_string(&asked).unwrap_or_default();
        if !told.is_empty() {
            break told;
        }
        assert!(Instant::now() < deadline, "it was told nothing");
        thread::sleep(Duration::from_millis(5));
    };
    assert!(
        told.contains(".gypaete/topics/one.md was not changed"),
        "{told}"
    );
    assert!(!topics.is_in_main("a"));
    topics
        .client
        .report(&one, AgentEvent::new(AgentEventKind::TurnStarted));
    topics.work("one", &one, "b", true);
    topics.review("one");
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert_eq!(
        Topics::states(&run),
        [("one", AutoState::Merged)],
        "{run:?}"
    );
}

#[test]
fn tests_that_fail_are_repaired_before_anything_is_merged() {
    let mut topics = Topics::new(&["one"], "test ! -e a", FAKE_AGENT);
    let begin = topics.begin(&["one"], true);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    topics.work("one", &one, "a", true);
    topics.review("one");
    let run = topics.wait_for(|run| run.words.contains("an agent repairs"));
    assert_eq!(run.step, AutoStep::Merging);
    topics.session(|session| session.cwd.ends_with(FOLDER) && session.agent == "claude");
    // Without the user nothing more comes of it: they give it up.
    let deadline = Instant::now() + PATIENCE;
    let give_up = ClientRequest::Together {
        repository: "app".to_owned(),
        request: TogetherRequest::Cancel,
    };
    while let ServerReply::Error(error) = topics.client.request(give_up.clone()) {
        assert!(Instant::now() < deadline, "{}", error.message);
        thread::sleep(Duration::from_millis(5));
    }
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(run.words.contains("gave its merge up"), "{}", run.words);
    assert!(!topics.is_in_main("a"));
}

#[test]
fn auto_mode_needs_what_checks_the_work_in_the_place_of_the_user() {
    let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
    topics.client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: false,
    });
    let begin = topics.begin(&["one"], false);
    let refusal = topics.client.expect_error(begin.clone());
    assert!(refusal.message.contains("not reviewed"), "{refusal:?}");
    topics.client.expect_ok(ClientRequest::SetReview {
        repository: "app".to_owned(),
        on: true,
    });
    let check = topics.app.join(".gypaete/check");
    let text = std::fs::read(&check).expect("the check");
    std::fs::remove_file(&check).expect("remove the check");
    let refusal = topics.client.expect_error(begin);
    assert!(refusal.message.contains("is missing"), "{refusal:?}");
    write_program(&check, std::str::from_utf8(&text).expect("a script"));
    // It stops when the agent that foresees says nothing, and when it is
    // told to.
    let begin = topics.begin(&["one", "two"], false);
    topics.client.expect_ok(begin.clone());
    let foresees = topics.session(|session| session.worktree.is_empty());
    topics
        .client
        .report(&foresees.id, AgentEvent::new(AgentEventKind::TurnEnded));
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(run.words.contains("without saying it"), "{}", run.words);
    topics.client.expect_ok(begin);
    topics.wait_for(|run| run.step == AutoStep::Foreseeing);
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::Stop { now: true }));
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(run.words.contains("you stopped it"), "{}", run.words);
}

#[test]
fn auto_mode_goes_on_with_another_daemon() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    topics.wait_for(|run| run.topics[0].worktree == "one");
    let Topics {
        client,
        app,
        daemon,
        directory,
    } = topics;
    drop((client, daemon));
    let daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);
    let mut topics = Topics {
        client,
        app,
        daemon,
        directory,
    };
    let run = topics.told().run.expect("it is kept");
    assert_eq!(Topics::states(&run), [("one", AutoState::Working)]);
    topics.work("one", &one, "a", true);
    topics.review("one");
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert_eq!(Topics::states(&run), [("one", AutoState::Merged)]);
    assert!(topics.is_in_main("a"));
}

/// What a review of auto-mode found, and that it does no more.
impl Topics {
    fn give_verdict(&mut self, worktree: &str, blocking: bool) {
        let reviewer =
            self.session(|session| session.worktree == worktree && session.is_reviewer());
        self.conclude(&reviewer.id, blocking);
    }

    fn conclude(&mut self, reviewer: &SessionId, blocking: bool) {
        let reply = self.client.request(ClientRequest::Reviewed {
            session: reviewer.clone(),
            verdict: verdict(blocking),
        });
        assert!(matches!(reply, ServerReply::Note(_)), "{reply:?}");
    }

    /// One whose tests failed, and whose merge an agent repaired by adding
    /// this file too.
    fn repaired_with(file: &str, words: &str) -> (Self, SessionId) {
        let check = "test ! -e a || test -e fixed";
        let mut topics = Self::new(&["one"], check, FAKE_CLAUDE);
        let begin = topics.begin(&["one"], false);
        topics.client.expect_ok(begin);
        let one = topics.agent_of("one");
        topics.work("one", &one, "a", true);
        topics.review("one");
        let agent =
            topics.session(|session| session.cwd.ends_with(FOLDER) && session.agent == "claude");
        topics
            .client
            .report(&agent.id, AgentEvent::new(AgentEventKind::TurnStarted));
        let folder = PathBuf::from(&agent.cwd);
        for (file, words) in [("fixed", "yes\n"), (file, words)] {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            std::fs::write(path, words).expect("write a file");
        }
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "--message", "fix"]);
        let reply = topics.client.request(ClientRequest::MarkReady {
            directory: text(&folder),
            summary: String::new(),
            session: Some(agent.id.clone()),
            answers: Vec::new(),
            card: Card::default(),
        });
        assert!(matches!(reply, ServerReply::Comparison(_)), "{reply:?}");
        (topics, agent.id)
    }

    /// Waits for the merge to be left to the user, for this reason.
    fn waits_for_you(&mut self, why: &str) {
        let run = self.wait_for(|run| run.words.contains("waits for you"));
        assert!(run.words.contains(why), "{}", run.words);
        assert!(!self.is_in_main("fixed"));
    }
}

/// Waits for what no event tells of.
fn wait_until(what: &str, mut is_it: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !is_it() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn auto_mode_merges_nothing_that_was_changed_after_the_last_review() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_CLAUDE);
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    topics.work("one", &one, "a", false);
    let asked = topics.directory.worktree("app", "one.asked");
    let asked = || std::fs::read_to_string(&asked).unwrap_or_default();
    let mut before = asked().len();
    topics.give_verdict("one", true);
    for (file, blocking) in [("b", true), ("c", false)] {
        // What blocks is written to it, and it goes on.
        wait_until("what blocks is given back", || asked().len() > before);
        before = asked().len();
        topics
            .client
            .report(&one, AgentEvent::new(AgentEventKind::TurnStarted));
        topics.work("one", &one, file, false);
        topics.give_verdict("one", blocking);
    }
    // It is sent back: its topic did not follow.
    wait_until("it is told what is missing", || {
        asked().contains("was not changed")
    });
    topics
        .client
        .report(&one, AgentEvent::new(AgentEventKind::TurnStarted));
    topics.work("one", &one, "unread", true);
    let run = topics.wait_for(|run| run.step == AutoStep::Over);
    assert_eq!(Topics::states(&run), [("one", AutoState::LeftOut)]);
    assert!(run.topics[0].words.contains("nobody read"), "{run:?}");
    assert!(!topics.is_in_main("unread") && !topics.is_in_main("a"));
}

#[test]
fn an_agent_that_ends_at_once_holds_no_other_topic() {
    let agent = "#!/bin/sh\ncase $PWD in */one) exit 1 ;; esac\nexec cat\n";
    let mut topics = Topics::new(&["one", "two"], "exit 0", agent);
    let begin = topics.begin(&["one", "two"], false);
    topics.client.expect_ok(begin);
    topics.foresee(&[("one", &["a"]), ("two", &["b"])]);
    let two = topics.agent_of("two");
    topics.work("two", &two, "b", true);
    topics.review("two");
    let is_merged = |run: &AutoRun| run.topics[1].state == AutoState::Merged;
    topics.wait_for(is_merged);
    assert!(topics.is_in_main("b"));
}

#[test]
fn an_agent_that_does_not_begin_holds_no_other_topic() {
    let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one", "two"], false);
    topics.client.expect_ok(begin);
    topics.foresee(&[("one", &["a"]), ("two", &["b"])]);
    // That of "one" says nothing, as one that asks whether to trust a folder.
    let two = topics.agent_of("two");
    topics.work("two", &two, "b", true);
    topics.review("two");
    let run = topics.wait_for(|run| {
        run.topics[1].state == AutoState::Merged && run.topics[0].state == AutoState::NeedsYou
    });
    assert!(topics.is_in_main("b"));
    assert!(run.topics[0].words.contains("has not begun"), "{run:?}");
}

#[test]
fn an_agent_that_is_closed_before_its_turn_holds_no_other_topic() {
    let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one", "two"], false);
    topics.client.expect_ok(begin);
    topics.foresee(&[("one", &["a"]), ("two", &["b"])]);
    let one = topics.session(|session| session.worktree == "one");
    let close = ClientRequest::CloseSession(one.id);
    topics.client.expect_ok(close);
    let two = topics.agent_of("two");
    topics.work("two", &two, "b", true);
    topics.review("two");
    topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(topics.is_in_main("b"));
}

#[test]
fn auto_mode_that_is_stopped_while_it_puts_worktrees_together_merges_nothing() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    // A large checkout.
    write_program(
        &topics.app.join(".git/hooks/post-checkout"),
        "#!/bin/sh\nsleep 1\n",
    );
    topics.work("one", &one, "a", true);
    topics.review("one");
    topics.wait_for(|run| run.step == AutoStep::Merging);
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::Stop { now: true }));
    // It is seen being put together, then given up.
    let holds = |topics: &mut Topics| {
        let worktrees = topics.client.worktrees("app");
        worktrees.iter().any(|one| one.together.is_some())
    };
    let folder = topics
        .directory
        .data_dir()
        .join("together/app")
        .join(FOLDER);
    wait_until("they are put together", || folder.exists());
    wait_until("it is given up", || !folder.exists());
    assert!(!holds(&mut topics));
    assert!(!topics.is_in_main("a"), "main moved once it was stopped");
    assert!(topics.directory.worktree("app", "one").exists());
}

#[test]
fn auto_mode_waits_for_the_answer_to_the_agent_that_repaired() {
    let (mut topics, agent) = Topics::repaired_with("other", "x\n");
    let reviewer = topics.session(|session| session.worktree == FOLDER && session.is_reviewer());
    ask_from(&mut topics.client, &agent, "Is it right?");
    topics
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnEnded));
    topics.conclude(&reviewer.id, false);
    topics.waits_for_you("Is it right?");
}

#[test]
fn auto_mode_leaves_a_record_that_a_repair_proposes_to_the_user() {
    let record = "# ADR-0001: Words\n\n- Status: Proposed\n\n## Decision\n\nWe do it.\n";
    let (mut topics, agent) = Topics::repaired_with("docs/adr/0001-words.md", record);
    topics
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnEnded));
    topics.review(FOLDER);
    topics.waits_for_you("docs/adr/0001-words.md");
}

#[test]
fn auto_mode_leaves_a_repair_of_the_check_to_the_user() {
    let (mut topics, agent) = Topics::repaired_with(".gypaete/check", "#!/bin/sh\nexit 0\n");
    topics
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnEnded));
    topics.review(FOLDER);
    topics.waits_for_you(".gypaete/check");
}

#[test]
fn auto_mode_starts_only_what_was_ticked_last() {
    for _ in 0..8 {
        let mut topics = Topics::new(&["one", "two"], "exit 0", FAKE_AGENT);
        let begin = topics.begin(&["one"], false);
        topics.client.expect_ok(begin);
        topics
            .client
            .expect_ok(Topics::asked(AutoRequest::Stop { now: true }));
        let begin = topics.begin(&["two"], false);
        topics.client.expect_ok(begin);
        let run = topics.wait_for(|run| {
            run.step == AutoStep::Over || run.topics.iter().any(|one| !one.worktree.is_empty())
        });
        assert_eq!(Topics::states(&run), [("two", AutoState::Working)]);
    }
}

#[test]
fn what_a_later_gypaete_kept_of_auto_mode_is_put_aside() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_AGENT);
    let most = Topics::asked(AutoRequest::SetMost(3));
    topics.client.expect_ok(most);
    let Topics {
        client,
        daemon,
        directory,
        ..
    } = topics;
    drop((client, daemon));
    let all = directory.0.path().join("data/sessions");
    let mut all = std::fs::read_dir(&all).expect("what is kept of the sessions");
    let of_this_one = all.next().expect("one").expect("one").path();
    let file = of_this_one.join("auto.json");
    assert!(file.exists());
    let later = "{\"version\": 2, \"runs\": [\"later\"]}";
    std::fs::write(&file, later).expect("write");
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(Topics::asked(AutoRequest::SetMost(4)));
    let aside = std::fs::read_to_string(of_this_one.join("auto.json.unusable"));
    assert_eq!(aside.expect("it is put aside"), later);
}

#[test]
fn auto_mode_closes_no_program_of_the_user() {
    let mut topics = Topics::new(&["one"], "exit 0", FAKE_AGENT);
    let begin = topics.begin(&["one"], false);
    topics.client.expect_ok(begin);
    let one = topics.agent_of("one");
    let path = topics.directory.worktree("app", "one");
    let editor = topics
        .client
        .try_create(CreateSession {
            program: "sleep".to_owned(),
            args: vec!["1000".to_owned()],
            cwd: text(&path),
            size: GridSize::new(80, 8),
            ..CreateSession::default()
        })
        .expect("it starts");
    topics.work("one", &one, "a", true);
    topics.review("one");
    let run = topics.wait_for(|run| run.topics[0].words.contains("a program of yours"));
    assert_eq!(run.topics[0].state, AutoState::NeedsYou);
    // Once it is ended, nothing holds it.
    let close = ClientRequest::CloseSession(editor.id);
    topics.client.expect_ok(close);
    topics.wait_for(|run| run.step == AutoStep::Over);
    assert!(topics.is_in_main("a"));
}

impl Topics {
    /// "one" changes what guards the merges: it is left to the user, who
    /// merges it while "two" is at work.
    fn where_the_user_merges_one(check: &str) -> Self {
        let mut topics = Self::new(&["one", "two"], check, FAKE_AGENT);
        let begin = topics.begin(&["one", "two"], false);
        topics.client.expect_ok(begin);
        topics.foresee(&[("one", &["a"]), ("two", &["b"])]);
        let (one, _two) = (topics.agent_of("one"), topics.agent_of("two"));
        topics.work("one", &one, "AGENTS.md", true);
        topics.review("one");
        topics.wait_for(|run| run.topics[0].state == AutoState::Ready);
        let head = git(
            &topics.directory.worktree("app", "one"),
            &["rev-parse", "HEAD"],
        );
        let merge = ClientRequest::Together {
            repository: "app".to_owned(),
            request: TogetherRequest::Merge(MergeTogether {
                worktrees: vec![Candidate {
                    name: "one".to_owned(),
                    head,
                }],
                close: vec![one],
                delete_branches: true,
                start: start(),
                ..MergeTogether::default()
            }),
        };
        topics.client.expect_ok(merge);
        topics.wait_for(|run| run.words.contains("another merge is under way"));
        topics
    }
}

#[test]
fn auto_mode_that_is_stopped_leaves_a_merge_of_the_user_alone() {
    let mut topics = Topics::where_the_user_merges_one("sleep 1");
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::Stop { now: true }));
    let file = topics.app.join("AGENTS.md");
    wait_until("the merge of the user goes on", || file.exists());
}

#[test]
fn auto_mode_repairs_no_merge_of_the_user() {
    let mut topics = Topics::where_the_user_merges_one("exit 1");
    loop {
        let worktrees = topics.client.worktrees("app");
        let told = worktrees.into_iter().find_map(|one| one.together);
        if told.is_some_and(|told| matches!(told.step, TogetherStep::Failed(_))) {
            break;
        }
        topics
            .client
            .event(|event| *event == ServerEvent::WorktreesChanged);
    }
    let run = topics.told().run.expect("it goes on");
    assert_eq!(run.topics[1].state, AutoState::Working);
    assert_ne!(run.step, AutoStep::Over);
    let sessions = topics.client.list();
    let repairs =
        |session: &SessionInfo| session.cwd.ends_with(FOLDER) && session.agent == "claude";
    assert!(!sessions.iter().any(repairs));
}

#[test]
fn auto_mode_that_is_stopped_while_a_repair_is_reviewed_gives_it_up() {
    let (mut topics, agent) = Topics::repaired_with("other", "x\n");
    topics
        .client
        .report(&agent, AgentEvent::new(AgentEventKind::TurnEnded));
    topics.session(|session| session.worktree == FOLDER && session.is_reviewer());
    topics
        .client
        .expect_ok(Topics::asked(AutoRequest::Stop { now: true }));
    let folder = topics
        .directory
        .data_dir()
        .join("together/app")
        .join(FOLDER);
    wait_until("it is given up", || !folder.exists());
    assert!(!topics.is_in_main("fixed"));
}

/// A repository `app` with the topics `voice` and `phone`, and a stand-in for
/// an agent.
struct OnTopics {
    directory: TestDir,
    claude: String,
}

impl OnTopics {
    fn write(app: &Path) {
        git(app, &["config", "user.name", "Someone"]);
        git(app, &["config", "user.email", "someone@example.invalid"]);
        for name in ["voice", "phone"] {
            let text = format!("# {name}\n\n- Stage: idea\n\nWhat for.\n");
            write_in(app, &format!(".gypaete/topics/{name}.md"), &text);
        }
        commit_all(app);
    }

    fn claude(directory: &TestDir) -> String {
        let program = directory.0.path().join("bin").join("claude");
        text(&write_program(&program, FAKE_CLAUDE))
    }

    fn new() -> (Self, Daemon, TestClient) {
        let directory = TestDir::new();
        let daemon = directory.start();
        let mut client = directory.client();
        let app = directory.repository("app");
        Self::write(&app);
        client.add_repository(&app, "").expect("added");
        client.expect_ok(ClientRequest::Subscribe);
        let claude = Self::claude(&directory);
        (Self { directory, claude }, daemon, client)
    }

    /// What was written to the agent of a worktree.
    fn asked(&self, worktree: &str) -> String {
        let file = format!("worktrees/app/{worktree}.asked");
        std::fs::read_to_string(self.directory.data_dir().join(file)).unwrap_or_default()
    }
}

/// Starts an agent in the worktree `name`, on a topic if one is given.
fn agent_on(client: &mut TestClient, claude: &str, name: &str, topic: &str) -> SessionId {
    let started = client.try_create(CreateSession {
        program: claude.to_owned(),
        env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
        cwd: "/".to_owned(),
        size: GridSize::new(80, 8),
        worktree: Some(branch("app", name)),
        topic: topic.to_owned(),
        ..CreateSession::default()
    });
    started.expect("the agent starts").id
}

fn propose_for(session: &SessionId, name: &str, topic: &str, beside: bool) -> ClientRequest {
    ClientRequest::Propose {
        session: session.clone(),
        proposal: Proposal {
            name: name.to_owned(),
            summary: "Dictate to an agent".to_owned(),
            message: "It has to be local.".to_owned(),
            topic: topic.to_owned(),
            beside,
            ..Proposal::default()
        },
    }
}

fn proposed_by(client: &mut TestClient, session: &SessionId) -> Vec<Proposal> {
    let mut sessions = client.list().into_iter();
    let info = sessions.find(|info| info.id == *session);
    info.expect("it is there").proposals
}

#[test]
fn a_topic_that_an_agent_is_on_is_not_proposed_again() {
    let (topics, _daemon, mut client) = OnTopics::new();
    let here = agent_on(&mut client, &topics.claude, "here", "");
    // Whatever the worktree is called: it is for what it was started on.
    let there = agent_on(&mut client, &topics.claude, "local-speech", "voice");
    let worktrees = client.worktrees("app");
    let speech = worktrees.iter().find(|one| one.name == "local-speech");
    assert_eq!(speech.expect("it is there").topic, "voice");

    // By the name of the topic, or by that of the worktree alone.
    for (name, topic) in [("dictation", "voice"), ("voice", "")] {
        let refusal = client.expect_error(propose_for(&here, name, topic, false));
        let who = format!("session {there} in the worktree local-speech");
        assert!(refusal.message.contains(&who), "{}", refusal.message);
        let to = format!("--to {there} gives");
        assert!(refusal.message.contains(&to), "{}", refusal.message);
    }
    assert!(proposed_by(&mut client, &here).is_empty());
    let refusal = client.expect_error(propose_for(&here, "bones", "bones", false));
    assert!(
        refusal.message.ends_with(": phone, voice"),
        "{}",
        refusal.message
    );
    let refusal = client.expect_error(propose_for(&there, "more", "voice", false));
    assert!(
        refusal.message.contains("your own work"),
        "{}",
        refusal.message
    );

    // On purpose, and the user sees beside whom.
    client.expect_ok(propose_for(&here, "dictation", "voice", true));
    let [proposal] = &proposed_by(&mut client, &here)[..] else {
        panic!("one is proposed");
    };
    assert_eq!(proposal.topic, "voice");
    assert_eq!(proposal.taken_by, "an agent in local-speech");

    // What waits for the user counts as well, but not for who proposed it.
    client.expect_ok(propose_for(&here, "phone", "", false));
    client.expect_ok(propose_for(&here, "pocket", "phone", false));
    assert_eq!(proposed_by(&mut client, &here).len(), 2);
    let refusal = client.expect_error(propose_for(&there, "phone", "", false));
    let to = format!("--to {here} has the agent that made it");
    assert!(refusal.message.contains(&to), "{}", refusal.message);
}

#[test]
fn a_proposal_goes_away_when_an_agent_comes_on_its_topic_first() {
    let (topics, daemon, mut client) = OnTopics::new();
    let here = agent_on(&mut client, &topics.claude, "here", "");
    client.expect_ok(propose_for(&here, "voice", "", false));
    client.expect_ok(propose_for(&here, "pocket", "phone", true));
    client.report(&here, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&here, Status::Working);
    client.events.clear();

    // The user starts one from its card, and another on the other topic.
    let there = agent_on(&mut client, &topics.claude, "voice", "voice");
    agent_on(&mut client, &topics.claude, "phone", "phone");
    let is_settled = |event: &ServerEvent| {
        matches!(event, ServerEvent::SessionChanged(info)
            if info.id == here
                && matches!(&info.proposals[..], [left] if !left.taken_by.is_empty()))
    };
    let ServerEvent::SessionChanged(info) = client.event(is_settled) else {
        unreachable!();
    };
    // What was to be beside another one stays.
    assert_eq!(info.proposals[0].topic, "phone");
    assert_eq!(info.proposals[0].taken_by, "an agent in phone");

    // Its agent is told once it is at rest, also by another daemon.
    assert_eq!(topics.asked("here"), "");
    drop(client);
    drop(daemon);
    let _daemon = topics.directory.start();
    let mut client = topics.directory.client();
    client.report(&here, AgentEvent::new(AgentEventKind::TurnEnded));
    wait_until("it was not told", || topics.asked("here").ends_with("\r\n"));
    let told = topics.asked("here");
    for part in [
        "The session you proposed in Gypaete is not proposed any more",
        &format!("session {there} in the worktree voice"),
        &format!("--to {there} gives"),
        "Dictate to an agent\n\nIt has to be local.",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
}

/// Two computers that have the same topics, with the stand-in for an agent on
/// the laptop, and an agent on the desktop that is on none.
fn topics_on_two_computers() -> (TwoComputers, String, SessionId) {
    let mut both = TwoComputers::new();
    let app = both.laptop.0.path().join("app");
    OnTopics::write(&app);
    let head = git(&app, &["rev-parse", "HEAD"]);
    main_until(&mut both.at_laptop, |main| main.head == head);
    main_until(&mut both.at_desktop, |main| main.head == head);
    let (on_laptop, on_desktop) = (
        OnTopics::claude(&both.laptop),
        OnTopics::claude(&both.desktop),
    );
    let here = agent_on(&mut both.at_desktop, &on_desktop, "here", "");
    (both, on_laptop, here)
}

/// Waits for what the agent of `session` proposes to be told so: who is on the
/// topic of each, by that topic.
fn taken_until(
    client: &mut TestClient,
    session: &SessionId,
    is_it: impl Fn(&[(&str, &str)]) -> bool,
) {
    let proposals = |info: &SessionInfo| {
        let proposals = info.proposals.iter();
        let taken: Vec<_> = proposals
            .map(|one| (one.topic.as_str(), one.taken_by.as_str()))
            .collect();
        is_it(&taken)
    };
    client.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info)
            if info.id == *session && proposals(info))
    });
}

#[test]
fn a_proposal_says_so_when_the_agent_of_the_other_computer_is_gone() {
    let (mut both, on_laptop, here) = topics_on_two_computers();
    both.at_desktop
        .expect_ok(propose_for(&here, "pocket", "phone", true));
    let there = agent_on(&mut both.at_laptop, &on_laptop, "phone", "phone");
    let on_it = "an agent in phone, on laptop";
    taken_until(&mut both.at_desktop, &here, |it| it == [("phone", on_it)]);
    both.at_desktop.events.clear();
    both.at_laptop.expect_ok(ClientRequest::CloseSession(there));
    taken_until(&mut both.at_desktop, &here, |it| it == [("phone", "")]);
}

#[test]
fn what_is_being_started_on_another_computer_is_not_taken_for_somebody_else() {
    let (mut both, on_laptop, here) = topics_on_two_computers();
    both.at_desktop
        .expect_ok(propose_for(&here, "pocket", "phone", true));
    both.at_desktop
        .expect_ok(propose_for(&here, "voice", "", false));
    let proposals = proposed_by(&mut both.at_desktop, &here);
    let voice = proposals.iter().find(|one| one.topic == "voice");
    let id = voice.expect("it is proposed").id;
    let hold = |held| ClientRequest::HoldProposal { id, held };
    let mut window = both.desktop.client();
    window.expect_ok(hold(true));
    // Nobody else starts it meanwhile.
    let refusal = both.at_desktop.expect_error(hold(true));
    assert!(
        refusal.message.contains("started already"),
        "{}",
        refusal.message
    );

    // Its agent appears there, then the one of another topic: whoever saw the
    // second one saw the first.
    agent_on(&mut both.at_laptop, &on_laptop, "voice", "voice");
    agent_on(&mut both.at_laptop, &on_laptop, "phone", "phone");
    let on_it = "an agent in phone, on laptop";
    taken_until(&mut both.at_desktop, &here, |it| {
        it.contains(&("phone", on_it))
    });
    assert_eq!(proposed_by(&mut both.at_desktop, &here).len(), 2);

    // The window is gone before it said what came of it: that agent is then
    // one that came on the topic.
    both.at_desktop.events.clear();
    drop(window);
    taken_until(&mut both.at_desktop, &here, |it| it == [("phone", on_it)]);
    let refusal = both.at_desktop.expect_error(hold(true));
    assert_eq!(refusal.code, ErrorCode::NotFound);
}

#[test]
fn an_agent_on_the_topic_on_another_computer_counts_too() {
    let (mut both, on_laptop, here) = topics_on_two_computers();
    agent_on(&mut both.at_laptop, &on_laptop, "local-speech", "voice");
    let refusal = both
        .at_desktop
        .expect_error(propose_for(&here, "voice", "", false));
    let who = "on the computer laptop, session ";
    assert!(refusal.message.contains(who), "{}", refusal.message);
    assert!(!refusal.message.contains("--to"), "{}", refusal.message);

    // One that appears there while a proposal waits here.
    both.at_desktop
        .expect_ok(propose_for(&here, "phone", "", false));
    both.at_desktop.events.clear();
    agent_on(&mut both.at_laptop, &on_laptop, "pocket", "phone");
    both.at_desktop.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info)
            if info.id == here && info.proposals.is_empty())
    });

    // One that does not answer is not waited for without end.
    both.apart();
    both.at_desktop
        .expect_ok(propose_for(&here, "voice", "", false));
}

#[test]
fn an_agent_at_work_is_told_after_its_step_what_cannot_wait() {
    let (topics, _daemon, mut client) = OnTopics::new();
    let here = agent_on(&mut client, &topics.claude, "here", "");
    let there = agent_on(&mut client, &topics.claude, "voice", "voice");
    client.report(&there, AgentEvent::new(AgentEventKind::TurnStarted));
    client.status(&there, Status::Working);
    client.expect_ok(ClientRequest::HandOver {
        from: here.clone(),
        to: there.clone(),
        summary: "Stop here".to_owned(),
        message: "The other one has it.".to_owned(),
        at_once: true,
    });
    let held = HandoverStep::Held("its agent takes it after the step it is at".to_owned());
    wait_for_handover(&mut client, &there, &held);

    let mut step = |takes_note| {
        client.request(ClientRequest::AgentEvent {
            session: there.clone(),
            event: AgentEvent::new(AgentEventKind::Unblocked),
            takes_note,
        })
    };
    // A step of one of its sub-agents, or a program of before.
    assert_eq!(step(false), ServerReply::Ok);
    let ServerReply::Note(note) = step(true) else {
        panic!("it is told");
    };
    assert!(
        note.ends_with("Stop here\n\nThe other one has it."),
        "{note}"
    );
    assert!(note.contains("directly comes first"), "{note}");
    assert_eq!(step(true), ServerReply::Ok);
    // Both sides see it, and nothing is typed in its terminal.
    wait_for_handover(&mut client, &there, &HandoverStep::Given);
    client.report(&there, AgentEvent::new(AgentEventKind::TurnEnded));
    client.status(&there, Status::Done);
    assert_eq!(topics.asked("voice"), "");
    assert!(client.list().iter().any(|info| info.id == there));
}
