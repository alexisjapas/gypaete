//! Computers on this one, each with directories of its own and a link on a
//! port of the loopback interface: nothing is sent beyond this computer,
//! and nothing listens on another interface.
//!
//! What is refused matters more here than what works: another computer
//! that is let in can type in the terminals of this one.

use std::fs;
use std::io::{BufRead, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_client::{Client, ClientEvent, OtherMain, WorktreeInfo, fetch_through_link};
use gypaete_proto::local::RuntimeDir;

#[path = "link/relays.rs"]
mod relays;

const LINK: &str = env!("CARGO_BIN_EXE_gypaete-link");

/// The longest a test waits for something that comes at once.
const PATIENCE: Duration = Duration::from_secs(20);

/// How many ports the tests of one process have. They take about 140.
const PORTS_OF_A_RUN: u16 = 300;

/// The ports for the tests of this process, below those the system gives to
/// who asks for any. The first one, of TCP, is what claims them from the same
/// tests when they run elsewhere at the same time.
static PORTS: LazyLock<(TcpListener, u16)> = LazyLock::new(|| {
    (20_000..32_000)
        .step_by(usize::from(PORTS_OF_A_RUN))
        .find_map(|first| Some((TcpListener::bind(("127.0.0.1", first)).ok()?, first)))
        .expect("ports for the tests")
});

static NEXT_PORT: AtomicU16 = AtomicU16::new(1);

/// A port for a computer or a relay of a test, which no other has: neither
/// one of this run, nor another program, nor a link that a run that was
/// killed left behind.
fn next_port() -> u16 {
    loop {
        let next = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
        assert!(next < PORTS_OF_A_RUN, "a run has more ports to take");
        let port = PORTS.1 + next;
        if is_free(port) {
            return port;
        }
    }
}

fn is_free(port: u16) -> bool {
    let in_use = |error: std::io::Error| error.kind() == std::io::ErrorKind::AddrInUse;
    ["127.0.0.1", "::1"].into_iter().all(|ip| {
        let held = UdpSocket::bind((ip, port)).is_err_and(in_use);
        !held && !TcpListener::bind((ip, port)).is_err_and(in_use)
    })
}

/// A computer: directories of its own, and a link that is stopped, its
/// daemon too, when the test ends.
struct Computer {
    root: PathBuf,
    port: u16,
    /// Its directories are where the user has theirs when no variable says
    /// otherwise, under `root`, and the link is given only the runtime
    /// directory, as a client gives it.
    users: bool,
    /// The program of its link.
    program: PathBuf,
}

impl Computer {
    fn new(test: &str, name: &str) -> Computer {
        Self::with(test, name, false)
    }

    /// A computer whose directories are those a user has, under a home of
    /// its own.
    fn like_the_users(test: &str, name: &str) -> Computer {
        Self::with(test, name, true)
    }

    fn with(test: &str, name: &str, users: bool) -> Computer {
        let root =
            std::env::temp_dir().join(format!("gypaete-link-{}-{test}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["run", "data", "config", "xdg", ".local/share/gypaete"] {
            fs::create_dir_all(root.join(directory)).expect("create the directories");
            fs::set_permissions(root.join(directory), fs::Permissions::from_mode(0o700))
                .expect("keep them to the user");
        }
        let port = next_port();
        let computer = Computer {
            root,
            port,
            users,
            program: PathBuf::from(LINK),
        };
        computer.write_book(&format!(
            r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false, "computers": []}}"#
        ));
        computer
    }

    fn data(&self) -> PathBuf {
        if self.users {
            self.root.join(".local/share/gypaete")
        } else {
            self.root.join("data")
        }
    }

    fn runtime(&self) -> RuntimeDir {
        if self.users {
            RuntimeDir::new(self.root.join("xdg/gypaete"))
        } else {
            RuntimeDir::new(self.root.join("run"))
        }
    }

    fn write_book(&self, text: &str) {
        let path = self.data().join("computers.json");
        fs::write(&path, text).expect("write the book");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("keep it");
    }

    fn book(&self) -> String {
        fs::read_to_string(self.data().join("computers.json")).unwrap_or_default()
    }

    /// A command of the link, run on this computer.
    fn command(&self, args: &[&str]) -> Command {
        self.command_of(&self.program, args)
    }

    /// A command of `program`, run on this computer: with its variables
    /// only, and none of the user.
    fn command_of(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("xdg"))
            .env("GYPAETE_RUNTIME_DIR", self.runtime().path())
            .env("GYPAETE_BIN", gypaete())
            // The relays of the tests come back within seconds.
            .env("GYPAETE_LINK_RELAY_WAIT_MS", "500")
            .env("GYPAETE_LOG", "debug");
        if !self.users {
            command.env("GYPAETE_DATA_DIR", self.data());
        }
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args)
            .stdin(Stdio::null())
            .output()
            .expect("run gypaete-link")
    }

    /// Starts a pairing, which waits for what is typed.
    fn pair(&self, args: &[&str]) -> Pairing {
        self.start(None);
        let mut child = self
            .command(&[&["pair"], args].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the pairing");
        let stdin = child.stdin.take();
        let (lines, said) = mpsc::channel();
        for output in [
            Box::new(child.stdout.take().expect("stdout")) as Box<dyn std::io::Read + Send>,
            Box::new(child.stderr.take().expect("stderr")),
        ] {
            let lines = lines.clone();
            thread::spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    if lines.send(line).is_err() {
                        return;
                    }
                }
            });
        }
        Pairing {
            child,
            stdin,
            said,
            heard: Vec::new(),
        }
    }

    /// Starts the link of this computer if it does not run, with the
    /// directories of this computer: one a client starts would have those
    /// of the tests, and so the data of the user.
    fn start(&self, pairing_seconds: Option<u32>) {
        if UnixStream::connect(self.runtime().link_socket()).is_ok() {
            return;
        }
        let mut link = self.command(&["run"]);
        if let Some(seconds) = pairing_seconds {
            link.env("GYPAETE_LINK_PAIRING_SECONDS", seconds.to_string());
        }
        let mut link = link
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(self.root.join("link.err")).expect("a log"))
            .spawn()
            .expect("start the link");
        let mut ready = String::new();
        BufReader::new(link.stdout.take().expect("stdout"))
            .read_line(&mut ready)
            .expect("ready");
        thread::spawn(move || link.wait());
        assert_eq!(
            ready.trim(),
            "ready",
            "{}",
            fs::read_to_string(self.root.join("link.err")).unwrap_or_default()
        );
    }

    /// The daemon of `computer`, through the link of this computer.
    fn connect_to(&self, computer: &str) -> Result<Client, String> {
        self.start(None);
        Client::connect_to_computer(
            &self.runtime(),
            computer,
            Path::new(LINK),
            "gypaete-link tests",
            |_| {},
        )
        .map_err(|error| report(&error))
    }

    fn log(&self) -> String {
        let mut log =
            fs::read_to_string(self.runtime().path().join("link.log")).unwrap_or_default();
        log.push_str(&fs::read_to_string(self.root.join("link.err")).unwrap_or_default());
        log.push_str(
            &fs::read_to_string(self.runtime().path().join("daemon.log")).unwrap_or_default(),
        );
        log
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = self.run(&["stop"]);
        let _ = Command::new(gypaete())
            .args(["daemon", "stop"])
            .env("GYPAETE_RUNTIME_DIR", self.runtime().path())
            .env("GYPAETE_DATA_DIR", self.data())
            .stdin(Stdio::null())
            .output();
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// The `gypaete` of this build, which the links start as the daemon.
fn gypaete() -> PathBuf {
    let program = Path::new(LINK).with_file_name("gypaete");
    assert!(
        program.exists(),
        "{} is missing: `cargo test --workspace` builds it",
        program.display()
    );
    program
}

/// An error with what caused it, as the commands say it.
fn report(error: &dyn std::error::Error) -> String {
    let mut words = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        words.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    words
}

/// A pairing that runs, in a terminal of its own.
struct Pairing {
    child: Child,
    stdin: Option<ChildStdin>,
    said: mpsc::Receiver<String>,
    heard: Vec<String>,
}

impl Pairing {
    /// Waits for a line that says `what`, and returns it.
    fn expect(&mut self, what: &str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.said.recv_timeout(left) {
                Ok(line) => {
                    self.heard.push(line.clone());
                    if line.contains(what) {
                        return line;
                    }
                }
                Err(_) => panic!("{what:?} was not said; it said:\n{}", self.heard.join("\n")),
            }
        }
    }

    /// The line to type on the other computer.
    fn line(&mut self) -> String {
        let line = self.expect("gypaete pair with ");
        line.trim()
            .strip_prefix("gypaete pair with ")
            .expect("the line")
            .to_owned()
    }

    /// The code shown, once the other computer joined.
    fn code(&mut self) -> String {
        self.expect("Both screens show a code");
        loop {
            let line = self.expect("");
            let line = line.trim();
            if !line.is_empty() {
                return line.to_owned();
            }
        }
    }

    fn answer(&mut self, answer: &str) {
        let stdin = self.stdin.as_mut().expect("the terminal");
        writeln!(stdin, "{answer}").expect("type");
    }

    /// Waits for the pairing to end, and says whether it paired.
    fn ended(mut self) -> bool {
        self.stdin = None;
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().expect("the pairing") {
                return status.success();
            }
            // What it says meanwhile is kept for the failure message.
            if let Ok(line) = self.said.recv_timeout(Duration::from_millis(100)) {
                self.heard.push(line);
            }
            assert!(Instant::now() < deadline, "the pairing did not end");
        }
    }
}

/// Pairs `a`, which calls the other `b_name`, and `b`, which calls it
/// `a_name`.
fn pair(a: &Computer, a_name: &str, b: &Computer, b_name: &str) {
    let mut asked = a.pair(&["--name", b_name]);
    let line = asked.line();
    let mut joining = b.pair(&["with", &line, "--name", a_name]);
    assert_eq!(asked.code(), joining.code(), "both show the same code");
    asked.answer("yes");
    joining.answer("yes");
    asked.expect("Paired.");
    joining.expect("Paired.");
    assert!(asked.ended() && joining.ended());
}

fn key(book: &str) -> String {
    let start = book.find("\"key\": \"").expect("a key") + 8;
    book[start..start + 64].to_owned()
}

fn is_closed(client: &Client) -> bool {
    client.list_sessions().is_err()
}

#[test]
fn two_computers_that_paired_reach_each_other_and_log_no_key() {
    let laptop = Computer::new("reach", "laptop");
    let desktop = Computer::new("reach", "desktop");
    let mut asked = laptop.pair(&["--name", "desktop"]);
    let line = asked.line();
    let mut joining = desktop.pair(&["with", &line, "--name", "laptop"]);
    let code = asked.code();
    assert_eq!(code, joining.code());
    assert_eq!(code.len(), 7, "six digits, in two groups: {code}");
    asked.answer("yes");
    joining.answer("y");
    assert!(asked.ended() && joining.ended());

    // Each knows the other, under the name it was given.
    assert!(laptop.book().contains("\"name\": \"desktop\""));
    assert!(desktop.book().contains("\"name\": \"laptop\""));
    let key_mode = |computer: &Computer| {
        fs::metadata(computer.data().join("computer.key"))
            .expect("a key")
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(key_mode(&laptop), 0o600);
    assert_eq!(key_mode(&desktop), 0o600);

    // Each reaches the daemon of the other, which its link starts.
    let to_desktop = laptop
        .connect_to("desktop")
        .expect("the laptop reaches the desktop");
    assert_eq!(to_desktop.list_sessions().expect("its sessions"), []);
    let to_laptop = desktop
        .connect_to("laptop")
        .expect("the desktop reaches the laptop");
    assert_eq!(to_laptop.list_sessions().expect("its sessions"), []);
    assert!(desktop.log().contains("comes from the computer \"laptop\""));

    // It says which Gypaete the other has, as its daemon tells it.
    let listed = laptop.run(&["computer", "list"]).stdout;
    let listed = String::from_utf8_lossy(&listed);
    let desktop_line = listed.lines().find(|line| line.starts_with("desktop "));
    assert!(
        desktop_line.is_some_and(|line| line.contains(env!("CARGO_PKG_VERSION"))),
        "{listed}"
    );

    // No key and no secret was written in a log.
    let secret = line.rsplit('#').next().expect("the secret").to_owned();
    let public = line
        .strip_prefix("gypaete-pair:")
        .and_then(|line| line.split('@').next())
        .expect("the key of the laptop")
        .to_owned();
    let mut words = vec![secret, public, key(&laptop.book()), key(&desktop.book())];
    for computer in [&laptop, &desktop] {
        let private = fs::read(computer.data().join("computer.key")).expect("the key");
        words.push(private.iter().map(|byte| format!("{byte:02x}")).collect());
    }
    for computer in [&laptop, &desktop] {
        let log = computer.log();
        assert!(
            log.contains("paired with"),
            "the log says what happened:\n{log}"
        );
        for word in &words {
            assert!(
                !log.contains(word.as_str()),
                "a key or a secret in the log:\n{log}"
            );
        }
    }
}

#[test]
fn a_computer_whose_key_is_not_listed_is_refused() {
    let laptop = Computer::new("unknown", "laptop");
    let desktop = Computer::new("unknown", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    // A third computer that knows where the desktop is and its key, but
    // that the desktop never paired with.
    let stranger = Computer::new("unknown", "stranger");
    stranger.write_book(&format!(
        r#"{{"accepting": true, "port": {}, "bind": ["127.0.0.1"], "local_network": false,
            "computers": [{{"name": "desktop", "key": "{}", "paired": 1, "connected": 0,
                            "addresses": ["127.0.0.1:{}"]}}]}}"#,
        stranger.port,
        key(&laptop.book()),
        desktop.port,
    ));
    let refused = stranger
        .connect_to("desktop")
        .expect_err("the desktop does not let the stranger in");
    assert!(
        refused.contains("desktop does not know this computer"),
        "{refused}"
    );
    assert!(
        desktop
            .log()
            .contains("refused a computer it does not know")
    );
    // The computers that are paired still reach it.
    laptop.connect_to("desktop").expect("the laptop is let in");
}

#[test]
fn a_line_with_another_secret_is_refused_and_ends_the_pairing() {
    let laptop = Computer::new("secret", "laptop");
    let desktop = Computer::new("secret", "desktop");
    let mut asked = laptop.pair(&[]);
    let line = asked.line();
    let (start, secret) = line.rsplit_once('#').expect("a secret");
    let other: String = secret
        .chars()
        .map(|digit| if digit == '0' { '1' } else { '0' })
        .collect();
    let joining = desktop.pair(&["with", &format!("{start}#{other}")]);
    assert!(!joining.ended());
    asked.expect("Not paired");
    assert!(!asked.ended());
    // Not even the right line is taken afterwards: one attempt per
    // pairing.
    let late = desktop.pair(&["with", &line]);
    assert!(!late.ended());
    assert!(!laptop.book().contains("\"name\""));
    assert!(!desktop.book().contains("\"name\""));
}

#[test]
fn a_code_refused_on_either_side_keeps_nothing_on_both() {
    for refusing in ["asked", "joining"] {
        let laptop = Computer::new(&format!("refused-{refusing}"), "laptop");
        let desktop = Computer::new(&format!("refused-{refusing}"), "desktop");
        let mut asked = laptop.pair(&[]);
        let line = asked.line();
        let mut joining = desktop.pair(&["with", &line]);
        assert_eq!(asked.code(), joining.code());
        let (yes, no) = if refusing == "asked" {
            (&mut joining, &mut asked)
        } else {
            (&mut asked, &mut joining)
        };
        yes.answer("yes");
        no.answer("no");
        no.expect("it was refused here");
        yes.expect("it was refused on the other computer");
        assert!(!asked.ended() && !joining.ended());
        assert!(!laptop.book().contains("\"name\""), "{refusing}");
        assert!(!desktop.book().contains("\"name\""), "{refusing}");
    }
}

#[test]
fn a_refusal_that_the_network_holds_back_still_reaches_the_other_computer() {
    let laptop = Computer::new("held", "laptop");
    let desktop = Computer::new("held", "desktop");
    let relay = Relay::new(&laptop);
    let mut asked = laptop.pair(&[]);
    let line = relay.line(&asked.line());
    let mut joining = desktop.pair(&["with", &line]);
    assert_eq!(asked.code(), joining.code());
    joining.answer("yes");
    // The no leaves the laptop while nothing it sends gets through, as on a
    // network that loses a few packets: it is sent again afterwards, as
    // long as the laptop has not closed the connection meanwhile.
    relay.hold(true);
    asked.answer("no");
    thread::sleep(Duration::from_millis(500));
    relay.hold(false);
    asked.expect("it was refused here");
    joining.expect("it was refused on the other computer");
    assert!(!asked.ended() && !joining.ended());
}

/// A relay of UDP in front of the link of a computer, which can hold back
/// what that link sends. Its threads wait until the tests end.
struct Relay {
    address: SocketAddr,
    holding: Arc<AtomicBool>,
}

impl Relay {
    fn new(computer: &Computer) -> Relay {
        let front = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("a port"));
        let back = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("a port"));
        let link = SocketAddr::from(([127, 0, 0, 1], computer.port));
        let address = front.local_addr().expect("its address");
        let holding = Arc::new(AtomicBool::new(false));
        let dialer = Arc::new(Mutex::new(None));
        {
            let (front, back, dialer) = (front.clone(), back.clone(), dialer.clone());
            thread::spawn(move || {
                let mut buffer = [0; 65_536];
                while let Ok((length, from)) = front.recv_from(&mut buffer) {
                    *dialer.lock().expect("the dialer") = Some(from);
                    let _ = back.send_to(&buffer[..length], link);
                }
            });
        }
        {
            let holding = holding.clone();
            thread::spawn(move || {
                let mut buffer = [0; 65_536];
                while let Ok(length) = back.recv(&mut buffer) {
                    let dialer = *dialer.lock().expect("the dialer");
                    if let Some(dialer) = dialer
                        && !holding.load(Ordering::SeqCst)
                    {
                        let _ = front.send_to(&buffer[..length], dialer);
                    }
                }
            });
        }
        Relay { address, holding }
    }

    /// `line`, which leads through the relay.
    fn line(&self, line: &str) -> String {
        let (key, rest) = line.split_once('@').expect("a key");
        let (_, secret) = rest.rsplit_once('#').expect("a secret");
        format!("{key}@{}#{secret}", self.address)
    }

    /// Drops what the link sends while `held`.
    fn hold(&self, held: bool) {
        self.holding.store(held, Ordering::SeqCst);
    }
}

#[test]
fn a_pairing_ends_when_its_time_has_passed() {
    let laptop = Computer::new("time", "laptop");
    let desktop = Computer::new("time", "desktop");

    // Nobody typed the line in time.
    let mut asked = Pairing::with_patience(&laptop, 2);
    let line = asked.line();
    asked.expect("the two minutes passed");
    assert!(!asked.ended());
    let late = desktop.pair(&["with", &line]);
    assert!(!late.ended());

    // The line was typed, and the code was not answered in time.
    let mut asked = Pairing::with_patience(&laptop, 3);
    let line = asked.line();
    let mut joining = desktop.pair(&["with", &line]);
    asked.code();
    joining.code();
    asked.expect("Not paired");
    joining.expect("Not paired");
    assert!(!asked.ended() && !joining.ended());
    assert!(!laptop.book().contains("\"name\""));
    assert!(!desktop.book().contains("\"name\""));
}

impl Pairing {
    /// A pairing on a link that is started for it, which waits `seconds`
    /// rather than two minutes.
    fn with_patience(computer: &Computer, seconds: u32) -> Pairing {
        let _ = computer.run(&["stop"]);
        computer.start(Some(seconds));
        computer.pair(&[])
    }
}

#[test]
fn a_computer_forgotten_while_connected_is_hung_up_on_and_refused() {
    let laptop = Computer::new("forgotten", "laptop");
    let desktop = Computer::new("forgotten", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let (hung_up, gone) = mpsc::channel();
    laptop.start(None);
    let connected = Client::connect_to_computer(
        &laptop.runtime(),
        "desktop",
        Path::new(LINK),
        "gypaete-link tests",
        move |event| {
            if event == ClientEvent::Disconnected {
                let _ = hung_up.send(());
            }
        },
    )
    .expect("the laptop reaches the desktop");
    assert_eq!(connected.list_sessions().expect("its sessions"), []);

    let forgot = desktop.run(&["computer", "forget", "laptop"]);
    assert!(forgot.status.success(), "{forgot:?}");
    gone.recv_timeout(PATIENCE)
        .expect("the connection of the laptop ends at once");
    assert!(is_closed(&connected));

    let refused = laptop.connect_to("desktop").expect_err("refused since");
    assert!(
        refused.contains("forgot this computer") || refused.contains("does not know"),
        "{refused}"
    );
}

#[test]
fn a_computer_that_does_not_accept_lets_nobody_in_and_still_reaches_the_other() {
    let laptop = Computer::new("closed", "laptop");
    let desktop = Computer::new("closed", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let off = desktop.run(&["computer", "accept", "off"]);
    assert!(off.status.success(), "{off:?}");
    let listed = String::from_utf8_lossy(&desktop.run(&["computer", "list"]).stdout).into_owned();
    assert!(listed.contains("accepting is off"), "{listed}");

    let refused = laptop.connect_to("desktop").expect_err("nobody is let in");
    assert!(refused.contains("does not answer"), "{refused}");
    desktop
        .connect_to("laptop")
        .expect("the desktop still reaches the laptop");

    let on = desktop.run(&["computer", "accept", "on"]);
    assert!(on.status.success(), "{on:?}");
    laptop.connect_to("desktop").expect("let in again");
}

#[test]
fn a_key_or_a_list_others_could_read_or_change_is_not_used() {
    let laptop = Computer::new("modes", "laptop");
    let desktop = Computer::new("modes", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.run(&["stop"]);

    let key = laptop.data().join("computer.key");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).expect("open the key");
    let refused = laptop.run(&["run"]);
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(said.contains("can be read by other users"), "{said}");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).expect("close the key");

    // A list others can change could have been given another key: the
    // link lets nobody in, and reaches nobody.
    let book = desktop.data().join("computers.json");
    desktop.run(&["stop"]);
    fs::set_permissions(&book, fs::Permissions::from_mode(0o666)).expect("open the list");
    let refused = laptop.connect_to("desktop").expect_err("not let in");
    assert!(!refused.is_empty());
    let refused = desktop.connect_to("laptop").expect_err("reaches nobody");
    assert!(refused.contains("no computer called laptop"), "{refused}");
    let listed = desktop.run(&["computer", "list"]);
    assert!(!listed.status.success());
    let said = String::from_utf8_lossy(&listed.stderr).into_owned();
    assert!(said.contains("can be changed by other users"), "{said}");
}

/// A link that a client starts is given the runtime directory. With the
/// directories of the user, it is no trial for all that: once paired, it
/// writes the entry that starts it with the session, and writes it again
/// when it starts and finds none (ADR 0062). A trial writes none.
#[test]
fn a_link_with_the_directories_of_the_user_writes_its_autostart_entry() {
    let laptop = Computer::like_the_users("autostart", "laptop");
    let desktop = Computer::new("autostart", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let entry = laptop.root.join("config/autostart/gypaete-link.desktop");
    let written = fs::read_to_string(&entry).expect("the entry is written at the pairing");
    assert!(written.contains("gypaete-link run\n"), "{written}");
    assert!(
        !desktop.root.join("config/autostart").exists(),
        "a trial writes no entry"
    );

    fs::remove_file(&entry).expect("remove the entry");
    laptop.run(&["stop"]);
    laptop.start(None);
    assert_eq!(
        fs::read_to_string(&entry).expect("written again as the link starts"),
        written
    );
}

/// Restarting the daemon replaces a link of another build by the one
/// beside the program that restarts it, and leaves one of the same build
/// as it is (ADR 0062).
#[test]
fn restarting_the_daemon_replaces_a_link_of_another_build() {
    let mut laptop = Computer::new("replaced", "laptop");
    // Another path is another build. A link rather than a copy: a file
    // being written cannot be run, and other tests start programs
    // meanwhile, which can hold it open for an instant.
    let directory = Path::new(LINK).with_file_name(format!("other-build-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("create it");
    let other = directory.join("gypaete-link");
    fs::hard_link(LINK, &other).expect("another build of the link");
    laptop.program = other.clone();
    laptop.start(None);
    let build = |computer: &Computer| {
        gypaete_client::ask_link(&computer.runtime(), serde_json::json!({"ask": "status"}))
            .expect("asked")
            .expect("a link runs")["build"]
            .as_str()
            .map(str::to_owned)
    };
    assert_eq!(build(&laptop), gypaete_proto::local::build_of(&other));

    let restart = |computer: &Computer| {
        let restarted = computer
            .command_of(&gypaete(), &["daemon", "restart"])
            .stdin(Stdio::null())
            .output()
            .expect("restart");
        assert!(restarted.status.success(), "{restarted:?}");
    };
    restart(&laptop);
    laptop.program = PathBuf::from(LINK);
    let this_build = gypaete_proto::local::build_of(Path::new(LINK));
    assert_eq!(build(&laptop), this_build, "{}", laptop.log());

    let process = fs::read_to_string(laptop.runtime().link_lock()).expect("its lock");
    restart(&laptop);
    assert_eq!(build(&laptop), this_build);
    assert_eq!(
        fs::read_to_string(laptop.runtime().link_lock()).expect("its lock"),
        process,
        "the link of this build is kept"
    );
    let _ = fs::remove_dir_all(&directory);
}

/// The window pairs, lets in or not, and forgets through the socket of the
/// link, as the command line does in a terminal (ADR 0062).
#[test]
fn the_window_pairs_closes_and_forgets_through_the_socket_of_the_link() {
    use gypaete_client::{Pairing, PairingNews, ask_link};

    let laptop = Computer::new("window", "laptop");
    let desktop = Computer::new("window", "desktop");
    laptop.start(None);
    desktop.start(None);
    let told = || {
        let (sender, told) = mpsc::channel();
        (move |news| drop(sender.send(news)), told)
    };
    let next = |told: &mpsc::Receiver<PairingNews>| {
        told.recv_timeout(PATIENCE)
            .expect("the pairing says something")
    };

    let (hear, asked_told) = told();
    let asked = Pairing::ask(&laptop.runtime(), Path::new(LINK), hear).expect("asked");
    let PairingNews::Waiting { line, seconds } = next(&asked_told) else {
        panic!("the line is shown first");
    };
    assert_eq!(seconds, 120);
    let (hear, joining_told) = told();
    let joining = Pairing::join(&desktop.runtime(), Path::new(LINK), &line, hear).expect("joining");
    let (PairingNews::Code { code, .. }, PairingNews::Code { code: same, .. }) =
        (next(&asked_told), next(&joining_told))
    else {
        panic!("both show a code");
    };
    assert_eq!(code, same);
    asked.answer(true).expect("yes on the laptop");
    joining.answer(true).expect("yes on the desktop");
    let PairingNews::Paired {
        name: desktop_name, ..
    } = next(&asked_told)
    else {
        panic!("paired on the laptop");
    };
    let PairingNews::Paired {
        name: laptop_name, ..
    } = next(&joining_told)
    else {
        panic!("paired on the desktop");
    };
    laptop
        .connect_to(&desktop_name)
        .expect("the laptop reaches the desktop");

    let answer = ask_link(
        &desktop.runtime(),
        serde_json::json!({"ask": "accept", "on": false}),
    )
    .expect("asked")
    .expect("a link runs");
    assert_eq!(answer, serde_json::json!({"ok": true}));
    assert!(
        desktop.book().contains("\"accepting\": false"),
        "{}",
        desktop.book()
    );
    // The window waits for the link to say that it is closed, as here.
    let status = || {
        ask_link(&desktop.runtime(), serde_json::json!({"ask": "status"}))
            .expect("asked")
            .expect("a link runs")
    };
    let accepting = |wanted: bool| {
        let until = Instant::now() + PATIENCE;
        while status()["accepting"] != wanted && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        status()
    };
    accepting(false);
    let refused = laptop
        .connect_to(&desktop_name)
        .expect_err("the desktop lets nobody in");
    assert!(refused.contains("does not answer"), "{refused}");
    ask_link(
        &desktop.runtime(),
        serde_json::json!({"ask": "accept", "on": true}),
    )
    .expect("open again");
    // On the port it had, though it was given up a moment before.
    let open = accepting(true);
    assert_eq!(open["accepting"], true, "{open}");
    assert!(open.get("bind_error").is_none(), "{open}");
    laptop
        .connect_to(&desktop_name)
        .expect("the laptop comes in again");

    let forget = serde_json::json!({"ask": "forget", "name": laptop_name});
    ask_link(&desktop.runtime(), forget.clone()).expect("forgotten");
    assert!(!desktop.book().contains("\"key\""), "{}", desktop.book());
    let again = ask_link(&desktop.runtime(), forget).expect_err("forgotten already");
    assert!(again.to_string().contains("no computer called"), "{again}");
}

/// A no on either computer ends the pairing on both, and keeps nothing.
#[test]
fn a_pairing_refused_in_the_window_keeps_nothing() {
    use gypaete_client::{Pairing, PairingNews};

    let laptop = Computer::new("window-no", "laptop");
    let desktop = Computer::new("window-no", "desktop");
    laptop.start(None);
    desktop.start(None);
    let (sender, asked_told) = mpsc::channel();
    let asked = Pairing::ask(&laptop.runtime(), Path::new(LINK), move |news| {
        let _ = sender.send(news);
    })
    .expect("asked");
    let next = |told: &mpsc::Receiver<PairingNews>| told.recv_timeout(PATIENCE).expect("told");
    let PairingNews::Waiting { line, .. } = next(&asked_told) else {
        panic!("the line first");
    };
    let (sender, joining_told) = mpsc::channel();
    let joining = Pairing::join(&desktop.runtime(), Path::new(LINK), &line, move |news| {
        let _ = sender.send(news);
    })
    .expect("joining");
    assert!(matches!(next(&asked_told), PairingNews::Code { .. }));
    assert!(matches!(next(&joining_told), PairingNews::Code { .. }));
    joining.answer(false).expect("not the same on the desktop");
    // The no of the desktop may have ended it here already.
    let _ = asked.answer(true);
    for told in [&asked_told, &joining_told] {
        let ended = next(told);
        assert!(matches!(ended, PairingNews::Ended { .. }), "{ended:?}");
    }
    assert!(!laptop.book().contains("\"key\""), "{}", laptop.book());
    assert!(!desktop.book().contains("\"key\""), "{}", desktop.book());
}

/// Disconnecting refuses a computer both ways until it is connected again,
/// without forgetting it (ADR 0062).
#[test]
fn a_computer_disconnected_while_connected_is_refused_both_ways_until_connected_again() {
    let laptop = Computer::new("disconnected", "laptop");
    let desktop = Computer::new("disconnected", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let (hung_up, gone) = mpsc::channel();
    laptop.start(None);
    let connected = Client::connect_to_computer(
        &laptop.runtime(),
        "desktop",
        Path::new(LINK),
        "gypaete-link tests",
        move |event| {
            if event == ClientEvent::Disconnected {
                let _ = hung_up.send(());
            }
        },
    )
    .expect("the laptop reaches the desktop");

    let off = desktop.run(&["computer", "disconnect", "laptop"]);
    assert!(off.status.success(), "{off:?}");
    gone.recv_timeout(PATIENCE)
        .expect("the connection of the laptop ends at once");
    assert!(is_closed(&connected));
    let listed = String::from_utf8_lossy(&desktop.run(&["computer", "list"]).stdout).into_owned();
    assert!(listed.contains("disconnected here"), "{listed}");

    let refused = laptop.connect_to("desktop").expect_err("refused since");
    assert!(refused.contains("disconnected this computer"), "{refused}");
    let refused = desktop.connect_to("laptop").expect_err("not dialed either");
    assert!(refused.contains("laptop is disconnected here"), "{refused}");
    assert!(
        desktop.book().contains("\"name\": \"laptop\""),
        "not forgotten"
    );

    let on = desktop.run(&["computer", "connect", "laptop"]);
    assert!(on.status.success(), "{on:?}");
    laptop.connect_to("desktop").expect("let in again");
    desktop.connect_to("laptop").expect("dialed again");
}

/// The icon of another computer follows the daemon of this one and starts
/// none: what the user stopped stays so, and is heard of once it runs again.
#[test]
fn a_client_that_waits_for_a_daemon_has_none_started() {
    let laptop = Computer::new("waits", "laptop");
    let desktop = Computer::new("waits", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.start(None);
    let socket = laptop.runtime().computer_socket("desktop").expect("a name");
    let daemon = |ask: &str| {
        let mut command = desktop.command_of(&gypaete(), &["daemon", ask]);
        let done = command.stdin(Stdio::null()).output().expect("run gypaete");
        assert!(done.status.success(), "{done:?}");
    };
    let waits = |times: usize| {
        let until = Instant::now() + PATIENCE;
        let said = || desktop.log().matches("waits for a daemon").count();
        while said() < times {
            assert!(Instant::now() < until, "{}", desktop.log());
            thread::sleep(Duration::from_millis(20));
        }
    };
    let connect = || {
        let (socket, (answered, answer)) = (socket.clone(), mpsc::channel());
        thread::spawn(move || {
            let client = Client::connect_waiting(&socket, "desktop", "gypaete-link tests", |_| {});
            let _ = answered.send(client.map_err(|error| report(&error)));
        });
        answer
    };

    // One that runs answers at once.
    drop(laptop.connect_to("desktop").expect("it starts the daemon"));
    let client = connect().recv_timeout(PATIENCE).expect("an answer");
    let client = client.expect("the daemon that runs");
    daemon("stop");
    assert!(is_closed(&client));

    let answer = connect();
    waits(1);
    assert!(!desktop.runtime().daemon_socket().exists(), "none started");
    assert!(answer.try_recv().is_err(), "it waits");
    // One started for another reason is the one it waited for.
    drop(laptop.connect_to("desktop").expect("it starts the daemon"));
    let client = answer.recv_timeout(PATIENCE).expect("an answer");
    let client = client.expect("the next daemon");
    client.list_sessions().expect("it answers");

    // While it waits, it is told that the way there is lost.
    daemon("stop");
    let answer = connect();
    waits(2);
    assert!(desktop.run(&["stop"]).status.success());
    let lost = answer.recv_timeout(PATIENCE).expect("an answer");
    let lost = lost.expect_err("the link there stopped");
    assert!(lost.contains("the link of desktop stopped"), "{lost}");
    assert!(!desktop.runtime().daemon_socket().exists(), "none started");
}

/// A daemon that follows the main branches of another computer never starts
/// the one there: what the user stopped stays so, whatever happens here, and
/// is followed again once it runs.
#[test]
fn following_a_computer_never_starts_its_daemon() {
    let (laptop, desktop) = two_with_a_repository("follows");
    let stopped = |times: usize| {
        let until = Instant::now() + PATIENCE;
        loop {
            let socket = desktop.runtime().daemon_socket();
            assert!(!socket.exists(), "one was started: {}", desktop.log());
            if desktop.log().matches("waits for a daemon").count() >= times {
                return;
            }
            assert!(Instant::now() < until, "nobody waits: {}", desktop.log());
            thread::sleep(Duration::from_millis(20));
        }
    };
    let link = |args: &[&str]| {
        let done = laptop.run(&[&["computer"], args].concat());
        assert!(done.status.success(), "{done:?}");
    };

    // The daemon of the desktop never ran.
    let here = AtHome::new(&laptop);
    stopped(1);
    // It runs: each follows the other.
    let there = AtHome::new(&desktop);
    let first = commit(&here.app, "first");
    here.main_until(|main| main.head == first);
    there.main_until(|main| main.head == first);
    let second = commit(&there.app, "second");
    there.main_until(|main| main.head == second);
    here.main_until(|main| main.head == second);

    // The user stops it, and the desktop is connected to again later.
    let mut stop = desktop.command_of(&gypaete(), &["daemon", "stop"]);
    let done = stop.stdin(Stdio::null()).output().expect("run gypaete");
    assert!(done.status.success(), "{done:?}");
    stopped(2);
    link(&["disconnect", "desktop"]);
    link(&["connect", "desktop"]);
    stopped(3);
    // Nor does git, which fetches as the laptop does when it was told of
    // something just before.
    let refused = fetch_through_link(&laptop.runtime(), "desktop", "app");
    let refused = refused.expect_err("nothing runs there").to_string();
    assert!(refused.contains("no daemon runs"), "{refused}");
    stopped(3);

    // What was made on both sides meanwhile comes once it runs again.
    let third = commit(&here.app, "third");
    here.main_until(|main| main.head == third);
    let there = AtHome::new(&desktop);
    there.main_until(|main| main.head == third);
    let fourth = commit(&there.app, "fourth");
    there.main_until(|main| main.head == fourth);
    here.main_until(|main| main.head == fourth);
}

/// Offline, a computer has no connection either way and binds nothing; it
/// pairs once it is left (ADR 0062).
#[test]
fn an_offline_computer_has_no_connection_and_binds_nothing() {
    let laptop = Computer::new("offline", "laptop");
    let desktop = Computer::new("offline", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let (hung_up, gone) = mpsc::channel();
    laptop.start(None);
    let connected = Client::connect_to_computer(
        &laptop.runtime(),
        "desktop",
        Path::new(LINK),
        "gypaete-link tests",
        move |event| {
            if event == ClientEvent::Disconnected {
                let _ = hung_up.send(());
            }
        },
    )
    .expect("the laptop reaches the desktop");

    let off = desktop.run(&["computer", "offline", "on"]);
    assert!(off.status.success(), "{off:?}");
    gone.recv_timeout(PATIENCE)
        .expect("the connection of the laptop ends at once");
    assert!(is_closed(&connected));
    let status = || {
        gypaete_client::ask_link(&desktop.runtime(), serde_json::json!({"ask": "status"}))
            .expect("asked")
            .expect("a link runs")
    };
    let until = Instant::now() + PATIENCE;
    while status()["addresses"] != serde_json::json!([]) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let offline = status();
    assert_eq!(offline["offline"], true, "{offline}");
    assert_eq!(offline["accepting"], false, "{offline}");
    let listed = String::from_utf8_lossy(&desktop.run(&["computer", "list"]).stdout).into_owned();
    assert!(listed.contains("This computer is offline"), "{listed}");

    let refused = laptop.connect_to("desktop").expect_err("nobody answers");
    assert!(refused.contains("is offline"), "{refused}");
    let refused = desktop.connect_to("laptop").expect_err("reaches nobody");
    assert!(refused.contains("this computer is offline"), "{refused}");
    let mut pairing = desktop.pair(&[]);
    let said = pairing.expect("offline");
    assert!(said.contains("offline"), "{said}");

    let on = desktop.run(&["computer", "offline", "off"]);
    assert!(on.status.success(), "{on:?}");
    let until = Instant::now() + PATIENCE;
    while status()["accepting"] != true && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    laptop.connect_to("desktop").expect("let in again");
    desktop.connect_to("laptop").expect("reaches it again");
}

/// Runs git in a directory without the configuration of whoever runs the
/// tests, and returns what it printed.
fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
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

fn commit(directory: &Path, file: &str) -> String {
    fs::write(directory.join(file), format!("{file}\n")).expect("write a file");
    git(directory, &["add", file]);
    git(directory, &["commit", "--quiet", "--message", file]);
    git(directory, &["rev-parse", "HEAD"])
}

/// A client of the daemon of a computer, which knows the repository `app`
/// there, and is told when its worktrees changed.
struct AtHome {
    client: Client,
    changed: mpsc::Receiver<()>,
    app: PathBuf,
}

impl AtHome {
    fn new(computer: &Computer) -> Self {
        let app = computer.root.join("app");
        // The daemon is started with the directories of that computer.
        let started = computer
            .command_of(&gypaete(), &["list"])
            .output()
            .expect("run gypaete");
        assert!(started.status.success(), "{started:?}");
        let (tell, changed) = mpsc::channel();
        let socket = computer.runtime().daemon_socket();
        let client = Client::connect(&socket, "gypaete-link tests", move |event| {
            if event == ClientEvent::WorktreesChanged {
                let _ = tell.send(());
            }
        })
        .expect("the daemon answers");
        client.subscribe().expect("subscribed");
        client
            .add_repository(&app.to_string_lossy(), "")
            .expect("added");
        Self {
            client,
            changed,
            app,
        }
    }

    /// Lists the worktrees until the main one is as wanted.
    fn main_until(&self, wanted: impl Fn(&WorktreeInfo) -> bool) -> WorktreeInfo {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let main = self
                .client
                .list_worktrees("app")
                .expect("listed")
                .swap_remove(0);
            if wanted(&main) {
                return main;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            self.changed
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("it stayed as it was: {main:?}"));
        }
    }
}

/// Two computers that are paired, each with a clone of the repository `app`
/// that its daemon knows.
fn two_with_a_repository(test: &str) -> (Computer, Computer) {
    let laptop = Computer::new(test, "laptop");
    let desktop = Computer::new(test, "desktop");
    let app = laptop.root.join("app");
    fs::create_dir_all(&app).expect("create the repository");
    git(&app, &["init", "--quiet", "--initial-branch", "main"]);
    commit(&app, "README");
    git(
        &desktop.root,
        &["clone", "--quiet", &app.to_string_lossy(), "app"],
    );
    pair(&laptop, "laptop", &desktop, "desktop");
    (laptop, desktop)
}

#[test]
fn main_branches_follow_each_other_over_the_link() {
    let (laptop, desktop) = two_with_a_repository("mains");
    let (here, there) = (AtHome::new(&laptop), AtHome::new(&desktop));

    let first = commit(&here.app, "first");
    here.main_until(|main| main.head == first);
    there.main_until(|main| main.head == first);
    assert!(there.app.join("first").exists(), "the files came too");
    git(&there.app, &["branch", "secret"]);
    let second = commit(&there.app, "second");
    there.main_until(|main| main.head == second);
    here.main_until(|main| main.head == second);
    assert_eq!(
        git(&here.app, &["for-each-ref", "--format=%(refname)"]),
        "refs/gypaete/desktop/main\nrefs/heads/main"
    );

    // Apart, each one goes its way. Together again, both say so, and
    // neither moves.
    let offline = laptop.run(&["computer", "offline", "on"]);
    assert!(offline.status.success(), "{offline:?}");
    let third = commit(&here.app, "third");
    let other = commit(&there.app, "other");
    here.main_until(|main| main.head == third);
    there.main_until(|main| main.head == other);
    let online = laptop.run(&["computer", "offline", "off"]);
    assert!(online.status.success(), "{online:?}");
    for (at, head, computer) in [(&here, &third, "desktop"), (&there, &other, "laptop")] {
        let main = at.main_until(|main| main.mains.iter().any(OtherMain::has_parted));
        assert_eq!(main.head, *head);
        let [parted] = main.mains.as_slice() else {
            panic!("one other computer: {:?}", main.mains);
        };
        assert_eq!(parted.computer, computer);
        assert!(parted.has_parted(), "{parted:?}");
        assert_eq!((parted.ahead, parted.behind), (1, 1));
    }

    // Joined on one, as the user asks it; the other follows.
    git(&here.app, &["config", "user.name", "Test"]);
    git(&here.app, &["config", "user.email", "test@example.invalid"]);
    let joined = laptop
        .command_of(&gypaete(), &["repo", "join", "app", "desktop"])
        .output()
        .expect("run gypaete");
    assert!(joined.status.success(), "{joined:?}");
    let head = git(&here.app, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(&here.app, &["rev-parse", "HEAD^1", "HEAD^2"]),
        format!("{third}\n{other}")
    );
    let main = there.main_until(|main| main.head == head && main.mains.is_empty());
    assert_eq!(main.mains, []);
    here.main_until(|main| main.mains.is_empty());
}

#[test]
fn only_a_repository_the_daemon_knows_is_served_and_only_to_a_paired_computer() {
    let (laptop, desktop) = two_with_a_repository("serve");
    let _there = AtHome::new(&desktop);
    laptop.start(None);
    let private = desktop.root.join("private");
    fs::create_dir_all(&private).expect("create the repository");
    git(&private, &["init", "--quiet", "--initial-branch", "main"]);
    commit(&private, "secret");

    let fetch = |repository: &str| {
        fetch_through_link(&laptop.runtime(), "desktop", repository)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    fetch("app").expect("a repository it knows");
    for unknown in [
        "private",
        &private.to_string_lossy(),
        "../private",
        "",
        "--help",
    ] {
        let refused = fetch(unknown).expect_err("it is not known");
        assert!(refused.contains("no repository is called"), "{refused}");
    }
    let stranger = fetch_through_link(&laptop.runtime(), "tablet", "app");
    let stranger = stranger.expect_err("no such computer").to_string();
    assert!(stranger.contains("no computer called tablet"), "{stranger}");

    // One that is being served is hung up on with its computer.
    let serving = fetch_through_link(&laptop.runtime(), "desktop", "app").expect("served");
    let off = desktop.run(&["computer", "disconnect", "laptop"]);
    assert!(off.status.success(), "{off:?}");
    let mut rest = Vec::new();
    serving
        .set_read_timeout(Some(PATIENCE))
        .expect("set a timeout");
    std::io::Read::read_to_end(&mut &serving, &mut rest).expect("it ends");
    let refused = fetch("app").expect_err("it is disconnected");
    assert!(refused.contains("disconnected"), "{refused}");
}

#[test]
fn nothing_is_pushed_into_another_computer() {
    let (laptop, desktop) = two_with_a_repository("push");
    let there = AtHome::new(&desktop);
    laptop.start(None);
    let head = git(&there.app, &["rev-parse", "main"]);
    let app = laptop.root.join("app");
    commit(&app, "mine");
    let helper = laptop.root.join("helper");
    fs::create_dir_all(&helper).expect("create a directory");
    std::os::unix::fs::symlink(gypaete(), helper.join("git-remote-gypaete")).expect("a link");
    let path = std::env::var("PATH").expect("a PATH");
    let run = |args: &[&str]| {
        laptop
            .command_of(
                Path::new("git"),
                &[&["-C", &app.to_string_lossy()], args].concat(),
            )
            .env("PATH", format!("{}:{path}", helper.display()))
            .output()
            .expect("run git")
    };
    let read = run(&["ls-remote", "gypaete::desktop/app"]);
    assert_eq!(
        String::from_utf8_lossy(&read.stdout),
        format!("{head}\tHEAD\n{head}\trefs/heads/main\n"),
        "{read:?}"
    );
    let pushed = run(&["push", "gypaete::desktop/app", "main:refs/heads/mine"]);
    assert!(!pushed.status.success());
    let said = String::from_utf8_lossy(&pushed.stderr);
    assert!(said.contains("nothing is pushed"), "{said}");
    assert_eq!(git(&there.app, &["branch", "--list", "mine"]), "");
}

/// Something asked of the link of a computer as a window asks it: lines of
/// JSON, both ways, until it is dropped.
struct Asked {
    stream: UnixStream,
    said: BufReader<UnixStream>,
}

impl Asked {
    fn of(computer: &Computer, mut request: serde_json::Value) -> Asked {
        computer.start(None);
        let stream = UnixStream::connect(computer.runtime().link_socket()).expect("the link");
        stream.set_read_timeout(Some(PATIENCE)).expect("a limit");
        let said = BufReader::new(stream.try_clone().expect("the same stream"));
        request["link"] = serde_json::json!(1);
        let mut asked = Asked { stream, said };
        asked.say(&request);
        asked
    }

    /// The page "Computers" of `computer`, shown until this is dropped.
    fn page(computer: &Computer) -> Asked {
        let page = Self::of(computer, serde_json::json!({"ask": "show"}));
        wait_for_status(computer, "the port is open", |status| {
            status["accepting"] == true && status["spent"] == false
        });
        page
    }

    /// Leaves the page of `computer`, and waits until it is: what it says of
    /// itself before that would be taken for the next page that is opened.
    fn leave(self, computer: &Computer) {
        drop(self);
        wait_for_status(computer, "the port is closed", |status| {
            status["accepting"] == false
        });
    }

    /// `computer` asks `other` to pair, as with a click on it in the list:
    /// what mDNS would tell of it is given instead.
    fn request(computer: &Computer, other: &Computer) -> Asked {
        let key = status(other)["key"].clone();
        let address = format!("127.0.0.1:{}", other.port);
        let request = serde_json::json!({"ask": "request", "key": key, "addresses": [address]});
        Self::of(computer, request)
    }

    fn say(&mut self, message: &serde_json::Value) {
        writeln!(self.stream, "{message}").expect("the link listens");
    }

    fn next(&mut self) -> serde_json::Value {
        let mut line = String::new();
        self.said
            .read_line(&mut line)
            .expect("the link says something");
        serde_json::from_str(&line).expect("a line of JSON")
    }

    /// Why it ended without a pairing.
    fn ended(&mut self) -> String {
        let said = self.next();
        let why = said["ended"].as_str();
        why.unwrap_or_else(|| panic!("it goes on: {said}"))
            .to_owned()
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn status(computer: &Computer) -> serde_json::Value {
    computer.start(None);
    gypaete_client::ask_link(&computer.runtime(), serde_json::json!({"ask": "status"}))
        .expect("asked")
        .expect("a link runs")
}

fn wait_for_status(computer: &Computer, what: &str, done: impl Fn(&serde_json::Value) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let now = status(computer);
        if done(&now) {
            return;
        }
        assert!(Instant::now() < deadline, "never: {what}: {now}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A computer whose page is shown is asked without a line, and nothing is
/// asked for there first (ADR 0067). Once the page is left, its port closes.
#[test]
fn a_computer_whose_page_is_shown_is_asked_to_pair_without_a_line() {
    let laptop = Computer::new("page", "laptop");
    let desktop = Computer::new("page", "desktop");
    assert_eq!(status(&desktop)["accepting"], false);
    Asked::page(&desktop).leave(&desktop);

    let mut page = Asked::page(&desktop);
    let mut request = Asked::request(&laptop, &desktop);
    let (there, here) = (page.next(), request.next());
    assert!(there["code"].is_string(), "{there}");
    assert_eq!(there["code"], here["code"]);
    page.say(&serde_json::json!({"request": there["request"], "answer": true}));
    assert!(!desktop.book().contains("\"key\""), "one yes keeps nothing");
    request.say(&serde_json::json!({"answer": true}));
    let (there, here) = (page.next(), request.next());
    assert_eq!(there["confirmed"], true, "{there}");
    assert_eq!(here["confirmed"], true, "{here}");
    drop(page);
    let name = |said: &serde_json::Value| said["paired"].as_str().expect("a name").to_owned();
    laptop.connect_to(&name(&here)).expect("one way");
    desktop.connect_to(&name(&there)).expect("and the other");
}

/// What a stranger can do to a computer whose page is shown: ask, a few
/// times, one at a time. A yes that comes late says nothing of the next
/// request.
#[test]
fn a_page_turns_away_who_was_refused_and_everyone_after_three_requests() {
    let laptop = Computer::new("bother", "laptop");
    let tower = Computer::new("bother", "tower");
    let desktop = Computer::new("bother", "desktop");
    let mut page = Asked::page(&desktop);

    let mut first = Asked::request(&laptop, &desktop);
    let shown = page.next();
    first.next();
    // Another one meanwhile is told to wait, and is not shown.
    let busy = Asked::request(&tower, &desktop).ended();
    assert!(busy.contains("being paired already"), "{busy}");
    page.say(&serde_json::json!({"request": shown["request"], "answer": false}));
    first.say(&serde_json::json!({"answer": true}));
    let refused = first.ended();
    assert!(
        refused.contains("refused on the other computer"),
        "{refused}"
    );
    page.ended();
    let again = Asked::request(&laptop, &desktop).ended();
    assert!(again.contains("takes no request now"), "{again}");

    // Another one that was not refused, with a late yes to the first.
    page.say(&serde_json::json!({"request": shown["request"], "answer": true}));
    let mut second = Asked::request(&tower, &desktop);
    let shown = page.next();
    assert_eq!(shown["request"], 2, "{shown}");
    second.next();
    page.say(&serde_json::json!({"request": 1, "answer": true}));
    page.say(&serde_json::json!({"answer": true}));
    second.say(&serde_json::json!({"answer": true}));
    thread::sleep(Duration::from_millis(300));
    assert!(!desktop.book().contains("\"key\""), "{}", desktop.book());
    assert!(!tower.book().contains("\"key\""), "{}", tower.book());
    drop(second);

    // Nobody said no to it here: it may ask again, and it is the third.
    page.say(&serde_json::json!({"request": 2, "answer": false}));
    page.ended();
    page.leave(&desktop);
    let mut page = Asked::page(&desktop);
    for _ in 0..3 {
        let mut request = Asked::request(&tower, &desktop);
        page.next();
        request.next();
        request.say(&serde_json::json!({"answer": false}));
        page.ended();
        request.ended();
    }
    wait_for_status(&desktop, "it is no longer seen", |status| {
        status["spent"] == true && status["accepting"] == false
    });
    drop(page);
    let mut page = Asked::page(&desktop);
    let _request = Asked::request(&laptop, &desktop);
    let shown = page.next();
    assert!(shown["code"].is_string(), "heard again: {shown}");
}

/// Whoever is told that a pairing is over can begin another one: it is over
/// for the link before it is said.
#[test]
fn another_pairing_can_begin_as_soon_as_one_is_said_to_be_over() {
    let laptop = Computer::new("over", "laptop");
    let key = status(&laptop)["key"].clone();
    for _ in 0..200 {
        let request = serde_json::json!({"ask": "request", "key": key, "addresses": []});
        let ended = Asked::of(&laptop, request).ended();
        assert!(ended.contains("this computer itself"), "{ended}");
    }
}

/// A page that is left refuses the request it showed, and a closed or an
/// offline computer is not asked.
#[test]
fn a_page_that_is_left_or_closed_keeps_nothing() {
    let laptop = Computer::new("left", "laptop");
    let desktop = Computer::new("left", "desktop");
    let mut page = Asked::page(&desktop);
    let mut request = Asked::request(&laptop, &desktop);
    page.next();
    request.next();
    request.say(&serde_json::json!({"answer": true}));
    drop(page);
    let refused = request.ended();
    assert!(
        refused.contains("refused on the other computer"),
        "{refused}"
    );
    assert!(!laptop.book().contains("\"key\""), "{}", laptop.book());
    assert!(!desktop.book().contains("\"key\""), "{}", desktop.book());

    let _page = Asked::page(&desktop);
    for command in [["accept", "off"], ["offline", "on"]] {
        let done = desktop.run(&[&["computer"], &command[..]].concat());
        assert!(done.status.success(), "{done:?}");
        wait_for_status(&desktop, "nobody comes in", |status| {
            status["accepting"] == false && status["seen"] == false
        });
    }
}

/// A request without a line does not get in where a line is shown, and does
/// not use it up.
#[test]
fn a_line_is_not_used_up_by_a_request_without_one() {
    let laptop = Computer::new("line-kept", "laptop");
    let desktop = Computer::new("line-kept", "desktop");
    let mut asked = desktop.pair(&[]);
    let line = asked.line();
    let refused = Asked::request(&laptop, &desktop).ended();
    assert!(refused.contains("takes no request now"), "{refused}");
    let mut joining = laptop.pair(&["with", &line]);
    assert_eq!(asked.code(), joining.code());
    asked.answer("no");
    joining.answer("no");
}

/// Two computers on which the user clicks at the same time pair once.
#[test]
fn two_computers_that_ask_each_other_at_once_pair() {
    let laptop = Computer::new("both", "laptop");
    let desktop = Computer::new("both", "desktop");
    let _pages = (Asked::page(&laptop), Asked::page(&desktop));
    let mut here = Asked::request(&laptop, &desktop);
    let mut there = Asked::request(&desktop, &laptop);
    let mut pages = _pages;
    // One of the two may have been shown on the page already when the other
    // was asked: it then goes on there.
    let first = here.next();
    let (code, on_page) = match there.next() {
        said if said["code"].is_string() => (said["code"].clone(), None),
        _ => {
            let shown = pages.1.next();
            (shown["code"].clone(), Some(shown["request"].clone()))
        }
    };
    if first["code"].is_string() {
        assert_eq!(first["code"], code);
        here.say(&serde_json::json!({"answer": true}));
        match on_page {
            None => there.say(&serde_json::json!({"answer": true})),
            Some(number) => pages
                .1
                .say(&serde_json::json!({"request": number, "answer": true})),
        }
        assert!(here.next()["paired"].is_string());
    } else {
        // The desktop was first, and is shown on the page of the laptop.
        let shown = pages.0.next();
        assert_eq!(shown["code"], code);
        there.say(&serde_json::json!({"answer": true}));
        pages
            .0
            .say(&serde_json::json!({"request": shown["request"], "answer": true}));
        assert!(there.next()["paired"].is_string());
    }
}

/// A link lets go of its port before it is said to have stopped, whatever
/// it is connected to: the one that takes its place, when Gypaete is
/// updated, finds it free.
#[test]
fn a_link_that_stopped_no_longer_holds_its_port() {
    let laptop = Computer::new("let-go", "laptop");
    let desktop = Computer::new("let-go", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    for _ in 0..5 {
        let there = laptop.connect_to("desktop").expect("the desktop");
        let here = desktop.connect_to("laptop").expect("the laptop");
        let stopped = laptop.run(&["stop"]);
        assert!(stopped.status.success(), "{stopped:?}");
        UdpSocket::bind(("127.0.0.1", laptop.port)).expect("the port is free at once");
        drop((there, here));
    }
}

/// A link whose port is still held, by the one before it or by another
/// program, says so, reaches the others meanwhile, and lets them in as soon
/// as the port is free, without being asked anything.
#[test]
fn a_link_that_finds_its_port_held_accepts_once_it_is_free() {
    let laptop = Computer::new("held-port", "laptop");
    let desktop = Computer::new("held-port", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    let status = || {
        gypaete_client::ask_link(&desktop.runtime(), serde_json::json!({"ask": "status"}))
            .expect("asked")
            .expect("a link runs")
    };
    let accepts = || {
        let until = Instant::now() + PATIENCE;
        while status()["accepting"] != true && Instant::now() < until {
            thread::sleep(Duration::from_millis(20));
        }
        let status = status();
        assert_eq!(status["accepting"], true, "{status}\n{}", desktop.log());
        assert!(status.get("bind_error").is_none(), "{status}");
    };

    // For an instant, as after a link that was just stopped.
    desktop.run(&["stop"]);
    let other = UdpSocket::bind(("127.0.0.1", desktop.port)).expect("the port of the desktop");
    desktop.start(None);
    thread::sleep(Duration::from_millis(300));
    drop(other);
    accepts();
    laptop.connect_to("desktop").expect("the laptop comes in");

    // For longer.
    desktop.run(&["stop"]);
    let other = UdpSocket::bind(("127.0.0.1", desktop.port)).expect("the port of the desktop");
    desktop.start(None);
    let to_laptop = desktop
        .connect_to("laptop")
        .expect("the desktop reaches the laptop meanwhile");
    let held = status();
    assert_eq!(held["accepting"], false, "{held}");
    let why = held["bind_error"].as_str().expect("why nobody comes in");
    assert!(why.contains(&desktop.port.to_string()), "{why}");
    assert!(why.contains("tried again"), "{why}");
    let listed = String::from_utf8_lossy(&desktop.run(&["computer", "list"]).stdout).into_owned();
    assert!(listed.contains("lets nobody in: cannot bind"), "{listed}");
    // The connection it dialed is not lost to a try that fails.
    thread::sleep(Duration::from_secs(2));
    assert!(!is_closed(&to_laptop), "{}", desktop.log());
    drop(other);
    accepts();
    laptop.connect_to("desktop").expect("the laptop comes in");
}
