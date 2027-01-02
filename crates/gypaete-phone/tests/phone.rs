//! The phone as its application has it, against a computer with a link and a
//! daemon of its own: both programs of this build, on the loopback
//! interface.

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::net::UdpSocket;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gypaete_client::{Client, CreateSession, InWorktree, PairingNews, RuntimeDir};
use gypaete_phone::{
    Answer, AskedWhat, Chosen, ComputerState, Ending, LineKind, Mark, Now, PairingStep,
    PairingWatcher, Phone, PhoneKey, Screen, ScreenWatcher, StepMark, Talk, TalkRow, Talked, Wait,
    Watcher,
};
use gypaete_term::GridSize;

const PATIENCE: Duration = Duration::from_secs(30);

/// A program of this build, which `cargo test --workspace` makes.
fn program(name: &str) -> PathBuf {
    let here = std::env::current_exe().expect("this test");
    let built = here.ancestors().map(|directory| directory.join(name));
    let mut programs = built.filter(|program| program.is_file());
    (programs.next()).unwrap_or_else(|| panic!("`cargo test --workspace` builds {name}"))
}

fn own_directory(path: &Path) {
    fs::create_dir_all(path).expect("a directory");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("its own");
}

/// The book of a link that only uses the loopback interface.
fn write_book(data: &Path, port: u16) {
    own_directory(data);
    let book = format!(
        r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false, "computers": []}}"#
    );
    let path = data.join("computers.json");
    fs::write(&path, book).expect("the book");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("its own");
}

/// A computer with its link and, once somebody comes, its daemon.
struct Computer {
    root: PathBuf,
}

impl Computer {
    fn new(root: PathBuf) -> Self {
        own_directory(&root.join("run"));
        // A port that is free now: nothing else on this computer asks for
        // one by its number.
        let port = UdpSocket::bind("127.0.0.1:0")
            .and_then(|socket| socket.local_addr())
            .expect("a port")
            .port();
        write_book(&root.join("data"), port);
        let computer = Self { root };
        let mut link = computer
            .command("gypaete-link", &["run"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the link starts");
        let mut ready = String::new();
        BufReader::new(link.stdout.take().expect("stdout"))
            .read_line(&mut ready)
            .expect("the link is ready");
        assert_eq!(ready.trim(), "ready");
        std::thread::spawn(move || link.wait());
        computer
    }

    fn runtime(&self) -> RuntimeDir {
        RuntimeDir::new(self.root.join("run"))
    }

    fn command(&self, name: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program(name));
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("GYPAETE_RUNTIME_DIR", self.runtime().path())
            .env("GYPAETE_DATA_DIR", self.root.join("data"))
            .env("GYPAETE_BIN", program("gypaete"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// A client on the computer itself, as its window is one.
    fn client(&self) -> Client {
        let started = self.command("gypaete", &["list"]).status();
        assert!(started.expect("the daemon").success());
        Client::connect(&self.runtime().daemon_socket(), "a test", |_| {}).expect("its daemon")
    }

    fn run(&self, name: &str, args: &[&str], directory: &Path) {
        let mut command = if name == "git" {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=test", "-c", "user.email=test@example.org"])
                .args(["-c", "init.defaultBranch=main"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null");
            git
        } else {
            self.command(name, args)
        };
        let done = command.current_dir(directory).output().expect("it runs");
        assert!(done.status.success(), "{args:?}: {done:?}");
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Ok(client) = Client::connect(&self.runtime().daemon_socket(), "a test", |_| {}) {
            for session in client.list_sessions().unwrap_or_default() {
                let _ = client.close_session(&session.id);
            }
        }
        let _ = self.command("gypaete-link", &["stop"]).output();
        let _ = self.command("gypaete", &["daemon", "stop"]).output();
    }
}

/// Everything a watcher is told, one after the other.
struct Told<T>(mpsc::Sender<T>);

impl Watcher for Told<()> {
    fn changed(&self) {
        let _ = self.0.send(());
    }
}

impl PairingWatcher for Told<PairingStep> {
    fn step(&self, step: PairingStep) {
        let _ = self.0.send(step);
    }
}

impl ScreenWatcher for Told<()> {
    fn changed(&self) {
        let _ = self.0.send(());
    }

    fn bell(&self) {}

    fn said(&self, _words: String) {}
}

struct Setup {
    phone: Arc<Phone>,
    changed: mpsc::Receiver<()>,
    computer: Computer,
    _root: Root,
}

/// Goes last.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

impl Setup {
    /// A phone paired with a computer.
    fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("gyp-ph-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let computer = Computer::new(root.join("pc"));
        let folder = root.join("ph");
        write_book(&folder.join("data"), 0);
        let (sender, changed) = mpsc::channel();
        let phone = Phone::start(
            folder.display().to_string(),
            "Pixel 9".to_owned(),
            Arc::new(Told(sender)),
        )
        .expect("the phone starts");
        assert!(phone.now().computers.is_empty());

        let (sender, asked) = mpsc::channel();
        let link = program("gypaete-link");
        let asking =
            gypaete_client::Pairing::ask_a_phone(&computer.runtime(), &link, move |news| {
                let _ = sender.send(news);
            })
            .expect("the computer shows a code");
        let Ok(PairingNews::Waiting { line, .. }) = asked.recv_timeout(PATIENCE) else {
            panic!("no line");
        };
        let (sender, steps) = mpsc::channel();
        let _pairing = phone.pair(line, Arc::new(Told(sender))).expect("it joins");
        let Ok(PairingStep::Confirm { code, .. }) = steps.recv_timeout(PATIENCE) else {
            panic!("no digits");
        };
        let Ok(PairingNews::Code { code: same, .. }) = asked.recv_timeout(PATIENCE) else {
            panic!("no digits on the computer");
        };
        assert_eq!(code, same);
        asking.answer(true).expect("yes");
        let paired = steps.recv_timeout(PATIENCE).expect("it ends");
        assert!(matches!(paired, PairingStep::Paired { .. }), "{paired:?}");
        Self {
            phone,
            changed,
            computer,
            _root: Root(root),
        }
    }

    /// Waits until the phone shows something, as told by its watcher alone.
    #[track_caller]
    fn shows<T>(&self, what: &str, found: impl Fn(&Now) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let now = self.phone.now();
            if let Some(found) = found(&now) {
                return found;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                self.changed.recv_timeout(left).is_ok(),
                "never shown: {what}: {now:#?}"
            );
        }
    }

    fn open(&self, session: &str) -> (Arc<Screen>, mpsc::Receiver<()>) {
        let (sender, changed) = mpsc::channel();
        let screen = self.phone.open(session.to_owned(), Arc::new(Told(sender)));
        screen.resize(50, 20, 10, 20);
        (screen, changed)
    }
}

/// Waits until a terminal shows a text, drawn from what changed only.
#[track_caller]
fn reads(screen: &Screen, changed: &mpsc::Receiver<()>, rows: &mut Vec<String>, text: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(drawing) = screen.draw() {
            if drawing.anew {
                *rows = vec![String::new(); usize::from(drawing.rows)];
            }
            for line in drawing.lines {
                let mut drawn = String::new();
                for run in line.runs {
                    while drawn.chars().count() < usize::from(run.col) {
                        drawn.push(' ');
                    }
                    drawn.push_str(&run.text);
                }
                rows[usize::from(line.row)] = drawn;
            }
        }
        if rows.iter().any(|row| row.contains(text)) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            changed.recv_timeout(left).is_ok(),
            "{text:?} is not in {rows:#?}"
        );
    }
}

#[test]
fn a_session_is_listed_and_used_from_the_phone_which_finds_it_again() {
    let setup = Setup::new("use");
    setup.shows("the computer answers", |now| {
        matches!(
            now.computers.first()?.state,
            ComputerState::Connected { .. }
        )
        .then_some(())
    });
    let here = setup.computer.client();
    here.create_session(CreateSession {
        program: "sh".to_owned(),
        args: vec!["-c".to_owned(), "echo ready; cat".to_owned()],
        cwd: "/".to_owned(),
        name: "a shell".to_owned(),
        size: GridSize::new(80, 24),
        ..CreateSession::default()
    })
    .expect("a session");
    let session = setup.shows("the session", |now| {
        let project = now.projects.iter().find(|one| one.name == "Terminals")?;
        project.places.first()?.sessions.first().cloned()
    });
    assert_eq!(session.title, "a shell");
    assert_eq!(session.mark, Mark::Program);

    let (screen, changed) = setup.open(&session.id);
    let mut rows = Vec::new();
    reads(&screen, &changed, &mut rows, "ready");
    screen.write("héllo from the phone".to_owned());
    screen.press(PhoneKey::Enter, false);
    reads(&screen, &changed, &mut rows, "héllo from the phone");
    // It took the size of the phone as the user wrote.
    let info = here.list_sessions().expect("the sessions");
    assert_eq!(info[0].size, GridSize::new(50, 20));

    // Out of sight and back: the same terminal goes on.
    setup.phone.rest(true);
    setup.shows("the computer is let go of", |now| {
        (!matches!(now.computers[0].state, ComputerState::Connected { .. })).then_some(())
    });
    setup.phone.rest(false);
    setup.shows("the computer is back", |now| {
        matches!(now.computers[0].state, ComputerState::Connected { .. }).then_some(())
    });
    screen.write("and again".to_owned());
    reads(&screen, &changed, &mut rows, "and again");
}

#[test]
fn a_question_is_answered_from_the_phone() {
    let setup = Setup::new("ask");
    let here = setup.computer.client();
    let session = here
        .create_session(CreateSession {
            program: "cat".to_owned(),
            cwd: "/".to_owned(),
            size: GridSize::new(80, 24),
            ..CreateSession::default()
        })
        .expect("a session");
    let asked = gypaete_client::Ask {
        title: "Which color?".to_owned(),
        context: "For the door.".to_owned(),
        queries: vec![gypaete_client::Query {
            text: "The color".to_owned(),
            choices: vec!["Red".to_owned(), "Blue".to_owned()],
            recommended: Some(1),
            ..Default::default()
        }],
        ..Default::default()
    };
    here.ask(&session.id, asked).expect("asked");
    let question = setup.shows("the question", |now| match now.waits.first()? {
        Wait::Question { question } => Some(question.clone()),
        _ => None,
    });
    assert_eq!(question.title, "Which color?");
    assert_eq!(question.queries[0].choices, ["Red", "Blue"]);
    assert_eq!(question.queries[0].recommended, Some(1));
    let answer = Answer {
        choice: Some(1),
        note: "a dark one".to_owned(),
    };
    // The program that asked is no agent: the answer is kept for the user.
    let is_given = setup.phone.answer(question.id, vec![answer]);
    assert!(!is_given.expect("answered"));
    setup.shows("nothing waits", |now| now.waits.is_empty().then_some(()));
    let list = here.list_questions().expect("the questions");
    let given = list.questions[0].answers.first().expect("an answer");
    assert_eq!((given.choice, given.note.as_str()), (Some(1), "a dark one"));
}

#[test]
fn a_worktree_that_nobody_reviewed_is_shown_ready_and_not_merged_from_the_phone() {
    let setup = Setup::new("ready");
    let here = setup.computer.client();
    let root = setup.computer.root.join("app");
    own_directory(&root);
    setup.computer.run("git", &["init", "-q"], &root);
    fs::write(root.join("a"), "a").expect("a file");
    setup.computer.run("git", &["add", "."], &root);
    setup.computer.run("git", &["commit", "-qm", "one"], &root);
    here.add_repository(&root.display().to_string(), "")
        .expect("the repository");
    let session = here
        .create_session(CreateSession {
            program: "cat".to_owned(),
            size: GridSize::new(80, 24),
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: "tarn".to_owned(),
                base: String::new(),
            }),
            ..CreateSession::default()
        })
        .expect("a worktree");
    let place = PathBuf::from(&session.cwd);
    fs::write(place.join("b"), "b").expect("a file");
    setup.computer.run("git", &["add", "."], &place);
    setup.computer.run("git", &["commit", "-qm", "two"], &place);
    here.mark_ready(&session.cwd, "A second file", Some(session.id))
        .expect("it is ready");

    let ready = setup.shows("it is ready", |now| match now.waits.first()? {
        Wait::Ready { ready } => Some(ready.clone()),
        _ => None,
    });
    assert_eq!(ready.summary, "A second file");
    assert!(
        ready.not_from_here.contains("Nobody reviewed it"),
        "{ready:?}"
    );
    setup.shows("its project", |now| {
        let project = now.projects.iter().find(|one| one.name == "app")?;
        project
            .places
            .iter()
            .find(|one| one.sessions.len() == 1)
            .map(|_| ())
    });
    let refused = setup
        .phone
        .merge(ready.repository, ready.worktree, ready.head)
        .expect_err("not from here");
    assert!(
        refused.to_string().contains("Nobody reviewed it"),
        "{refused}"
    );
    assert!(!root.join("b").exists());
}

/// A stand-in for Claude Code without its terminal. Told "write", it asks to
/// write a long file; told "ask", it asks a question; told anything else, it
/// says it again.
const TALKER: &str = r##"#!/bin/sh
say() {
  echo '{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start"}}'
  echo '{"type":"assistant","parent_tool_use_id":null,"message":{"model":"claude-opus-5-6","content":[{"type":"text","text":"'"$1"'"}]}}'
}
uses() {
  echo '{"type":"assistant","parent_tool_use_id":null,"message":{"model":"claude-opus-5-6","content":[{"type":"tool_use","id":"'$1'","name":"'$2'","input":'"$3"'}]}}'
  echo '{"type":"control_request","request_id":"'$1'","request":{"subtype":"can_use_tool","tool_name":"'$2'","input":'"$3"',"tool_use_id":"'$1'"}}'
}
ends() {
  echo '{"type":"result","subtype":"success","is_error":false,"num_turns":1,"duration_ms":3000,"terminal_reason":"completed","result":""}'
}
while read -r line; do
  case $line in
    *'"subtype":"initialize"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"gypaete-1","response":{"commands":[],"models":[]}}}';;
    *'"control_response"'*'"behavior":"allow"'*'"chosen'*|*'"control_response"'*'Blue'*)
      say "Blue it is"; ends;;
    *'"control_response"'*'"behavior":"allow"'*) say "Written"; ends;;
    *'"control_response"'*) say "Not written"; ends;;
    *'"type":"user"'*)
      uuid=${line##*'"uuid":"'}; uuid=${uuid%%'"'*}
      echo '{"type":"command_lifecycle","command_uuid":"'$uuid'","state":"started"}'
      case $line in
        *'"write"'*)
          content=$(seq 1 400 | sed 's/^/line /' | tr '\n' '|' | sed 's/|/\\n/g')
          uses w$((n=n+1)) Write '{"file_path":"/long.txt","content":"'"$content"'"}';;
        *'"ask"'*)
          uses q$((n=n+1)) AskUserQuestion '{"questions":[{"question":"Which color?","header":"Color","multiSelect":false,"options":[{"label":"Red","description":"Warm"},{"label":"Blue","description":"Cold"}]}]}';;
        *) say "I **heard** you"; ends;;
      esac;;
  esac
done
"##;

/// A conversation as the phone has it on its screen: changed by what is
/// drawn, and by nothing else.
struct Shown {
    talk: Arc<Talk>,
    changed: mpsc::Receiver<()>,
    rows: Vec<TalkRow>,
}

impl Shown {
    #[track_caller]
    fn until<T>(&mut self, what: &str, found: impl Fn(&[TalkRow], &Talked) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(mut drawn) = self.talk.draw() {
                let from = drawn.from as usize;
                let rows = std::mem::take(&mut drawn.rows);
                self.rows.splice(from..from + drawn.replaced as usize, rows);
                if let Some(found) = found(&self.rows, &drawn) {
                    return found;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                self.changed.recv_timeout(left).is_ok(),
                "never shown: {what}: {:#?}",
                self.rows
            );
        }
    }

    #[track_caller]
    fn until_it_says(&mut self, words: &str) {
        self.until(words, |rows, now| {
            let says = |row: &TalkRow| matches!(row, TalkRow::Words { text, .. } if text == words);
            (rows.iter().any(says) && now.since == 0).then_some(())
        });
    }
}

#[test]
fn an_agent_without_its_terminal_is_read_answered_and_told_from_the_phone() {
    let setup = Setup::new("talk");
    let here = setup.computer.client();
    let agent = setup.computer.root.join("claude");
    fs::write(&agent, TALKER).expect("the stand-in");
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).expect("it runs");
    here.create_session(CreateSession {
        program: agent.display().to_string(),
        cwd: "/".to_owned(),
        size: GridSize::new(80, 24),
        conversation: true,
        trusted: true,
        ..CreateSession::default()
    })
    .expect("a session");
    let session = setup.shows("the session", |now| {
        let project = now.projects.iter().find(|one| one.name == "Terminals")?;
        project.places.first()?.sessions.first().cloned()
    });
    assert!(session.talks);

    let (sender, changed) = mpsc::channel();
    let mut shown = Shown {
        talk: setup.phone.talk(session.id, Arc::new(Told(sender))),
        changed,
        rows: Vec::new(),
    };
    shown.until("it is there", |_, now| now.ready.then_some(()));
    shown.talk.say("hello\n".to_owned()).expect("said");
    shown.until_it_says("I **heard** you");
    assert!(matches!(&shown.rows[0], TalkRow::Said { text, .. } if text == "hello"));
    let last = shown.until("the end of the turn", |rows, _| match rows.last()? {
        TalkRow::Ended { how, words, .. } => Some((*how, words.clone())),
        _ => None,
    });
    assert_eq!(last, (Ending::Done, "Done".to_owned()));

    // What is to be allowed is long: not before all of it was read.
    shown.talk.say("write".to_owned()).expect("said");
    let asked = shown.until("a file to write", |_, now| now.asked.clone());
    assert_eq!(asked.question, "Change this file?");
    let AskedWhat::Step { step } = asked.what else {
        panic!("a step: {asked:?}");
    };
    assert_eq!(step.file, "long.txt");
    assert!(step.lines.len() < 400 && step.left.contains("lines are missing"));
    let refused = shown.talk.allow(asked.id.clone()).expect_err("not whole");
    assert!(refused.to_string().contains("read it first"), "{refused}");
    let whole = shown.talk.read_asked(asked.id.clone()).expect("the rest");
    assert_eq!((whole.lines.len(), whole.left.as_str()), (400, ""));
    let last = &whole.lines[399];
    assert_eq!((last.kind, last.number), (LineKind::Added, 400));
    assert_eq!(last.text, "line 400");
    shown.talk.allow(asked.id.clone()).expect("allowed");
    shown.until_it_says("Written");
    // Once: the same answer is not for what is asked next.
    let late = shown.talk.allow(asked.id).expect_err("no longer asked");
    assert!(late.to_string().contains("answered already"), "{late}");

    shown.talk.say("write".to_owned()).expect("said");
    let asked = shown.until("another file", |_, now| now.asked.clone());
    assert!(shown.talk.allow(asked.id.clone()).is_err());
    let instead = "Not there".to_owned();
    shown.talk.refuse(asked.id, instead).expect("refused");
    shown.until_it_says("Not written");
    shown.until("the step that was not done", |rows, _| {
        let mut steps = rows.iter().filter_map(|row| match row {
            TalkRow::Steps { steps, .. } => steps.last(),
            _ => None,
        });
        let last = steps.next_back()?;
        matches!(last.state, StepMark::Refused | StepMark::Failed).then_some(())
    });

    shown.talk.say("ask".to_owned()).expect("said");
    let asked = shown.until("a question", |_, now| now.asked.clone());
    let AskedWhat::Questions { questions } = &asked.what else {
        panic!("questions: {asked:?}");
    };
    assert_eq!(questions[0].question, "Which color?");
    assert_eq!(questions[0].choices[1].label, "Blue");
    assert!(shown.talk.allow(asked.id.clone()).is_err());
    let blue = Chosen {
        labels: vec!["Blue".to_owned()],
        words: String::new(),
    };
    shown.talk.answer(asked.id, vec![blue]).expect("answered");
    shown.until_it_says("Blue it is");

    // Out of sight and back: what was shown stays, and goes on.
    let before = shown.rows.clone();
    setup.phone.rest(true);
    setup.shows("the computer is let go of", |now| {
        (!matches!(now.computers[0].state, ComputerState::Connected { .. })).then_some(())
    });
    setup.phone.rest(false);
    setup.shows("the computer is back", |now| {
        matches!(now.computers[0].state, ComputerState::Connected { .. }).then_some(())
    });
    shown.talk.say("again".to_owned()).expect("said");
    shown.until("what is new", |rows, now| {
        (rows.len() > before.len() && now.since == 0).then_some(())
    });
    assert_eq!(shown.rows[..before.len()], before[..]);
}

#[test]
fn an_agent_that_goes_to_its_terminal_and_back_is_found_again_on_the_phone() {
    let setup = Setup::new("switch");
    let here = setup.computer.client();
    let agent = setup.computer.root.join("claude");
    let talker = TALKER.replacen(
        "say() {",
        "case \" $* \" in *\" --print \"*) ;; *) echo in its terminal; exec cat;; esac\nsay() {",
        1,
    );
    fs::write(&agent, talker).expect("the stand-in");
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).expect("it runs");
    let session = here
        .create_session(CreateSession {
            program: agent.display().to_string(),
            cwd: "/".to_owned(),
            size: GridSize::new(80, 24),
            conversation: true,
            trusted: true,
            ..CreateSession::default()
        })
        .expect("a session");
    let id = setup.shows("the session", |now| {
        let project = now.projects.iter().find(|one| one.name == "Terminals")?;
        let session = project.places.first()?.sessions.first()?;
        session.talks.then(|| session.id.clone())
    });
    // Left open on the phone all along.
    let (screen, changed) = setup.open(&id);
    let to = |conversation| gypaete_client::SwitchSession {
        conversation,
        start: gypaete_client::StartSession {
            size: GridSize::new(80, 24),
            ..Default::default()
        },
        trusted: true,
    };
    here.switch_session(&session.id, to(false))
        .expect("it goes");
    setup.shows("it is in its terminal", |now| {
        let project = now.projects.iter().find(|one| one.name == "Terminals")?;
        let session = project.places.first()?.sessions.first()?;
        (!session.talks && session.mark != Mark::Stopped).then_some(())
    });
    reads(&screen, &changed, &mut Vec::new(), "in its terminal");
}
