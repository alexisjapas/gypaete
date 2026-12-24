//! The icon as a desktop sees it: the real program, on a session bus that
//! the test starts for itself, in front of what a notification area is to
//! an icon. The daemon runs in the test process; the window and the
//! `gypaete` program are scripts that say what they were asked.
//!
//! Nothing here reaches the session bus of whoever runs the tests.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_client::{
    AgentEvent, AgentEventKind, Client, CreateSession, RuntimeDir, SessionId, WindowRequest,
    WindowSocket,
};
use gypaete_daemon::{Daemon, DaemonConfig, GitCli, ThreadLauncher};
use gypaete_term::GridSize;
use zbus::zvariant::{OwnedValue, Value};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the icon says once the program of a window it started is over, and
/// it would start another one.
const ENDED: &str = "the program of a window ended";

const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU: &str = "com.canonical.dbusmenu";

/// What a notification area is to an icon: where it says that it is there.
struct Watcher {
    registered: Sender<String>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str) {
        let _ = self.registered.send(service.to_owned());
    }

    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// A line of the menu of the icon, as a notification area reads it.
#[derive(Debug)]
struct Line {
    id: i32,
    label: String,
    enabled: bool,
    separator: bool,
    lines: Vec<Line>,
}

impl Line {
    fn read(line: &Value<'_>) -> Self {
        let line = match line {
            Value::Value(inner) => inner,
            other => other,
        };
        let Value::Structure(fields) = line else {
            panic!("not a line of a menu: {line:?}");
        };
        let [Value::I32(id), Value::Dict(properties), Value::Array(lines)] = fields.fields() else {
            panic!("not a line of a menu: {line:?}");
        };
        let mut read = Line {
            id: *id,
            label: String::new(),
            enabled: true,
            separator: false,
            lines: lines.inner().iter().map(Line::read).collect(),
        };
        for (name, value) in properties.iter() {
            let value = match value {
                Value::Value(inner) => inner,
                other => other,
            };
            match (name, value) {
                (Value::Str(name), Value::Str(label)) if name.as_str() == "label" => {
                    read.label = label.to_string();
                }
                (Value::Str(name), Value::Str(kind)) if name.as_str() == "type" => {
                    read.separator = kind.as_str() == "separator";
                }
                (Value::Str(name), Value::Bool(enabled)) if name.as_str() == "enabled" => {
                    read.enabled = *enabled;
                }
                _ => {}
            }
        }
        read
    }

    /// The line as a test names it: its label, `---` for a separator, and
    /// brackets around what a click does nothing to.
    fn named(&self) -> String {
        if self.separator {
            "---".to_owned()
        } else if self.enabled {
            self.label.clone()
        } else {
            format!("[{}]", self.label)
        }
    }
}

/// The lines of a menu as a test names them, those behind a line after it
/// and indented.
fn named(lines: &[Line]) -> Vec<String> {
    let mut names = Vec::new();
    for line in lines {
        names.push(line.named());
        names.extend(
            named(&line.lines)
                .into_iter()
                .map(|name| format!("  {name}")),
        );
    }
    names
}

/// A desktop for one test: a session bus of its own, the directories of a
/// Gypaete of its own, and the programs that go with the icon.
struct Desktop {
    root: PathBuf,
    runtime_dir: RuntimeDir,
    bus: Child,
    address: String,
    /// The connection of the notification area, once there is one.
    panel: Option<zbus::blocking::Connection>,
    /// The names under which icons said that they are there.
    registered: Receiver<String>,
    register: Sender<String>,
    /// Told each time something on the bus says that it changed, with the
    /// name of what it says.
    changed: Receiver<String>,
    /// What the scripts that stand for the window and for `gypaete` were
    /// run with, a line each.
    ran: Receiver<String>,
}

impl Desktop {
    /// A session bus, without a notification area yet.
    fn without_a_panel() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // Short on purpose: the path of a socket is limited to about a
        // hundred bytes.
        let root = std::env::temp_dir().join(format!(
            "gyp-t-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runtime_dir = RuntimeDir::new(root.join("run"));
        runtime_dir.create().expect("create the runtime directory");

        // What the scripts say goes through a pipe that this end keeps
        // open both ways: no script waits for a reader, and the reader is
        // never told that the last writer left.
        let said = root.join("said");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &said,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .expect("create the pipe of the scripts");
        let pipe = File::options()
            .read(true)
            .write(true)
            .open(&said)
            .expect("open the pipe of the scripts");
        let (sender, ran) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });

        install(&root, "bin", "");

        // A session bus with nothing on it, where this user may do
        // anything.
        let configuration = root.join("bus.conf");
        std::fs::write(
            &configuration,
            format!(
                "<!DOCTYPE busconfig PUBLIC \
                 \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig>\n\
                 <type>session</type>\n\
                 <listen>unix:path={}</listen>\n\
                 <auth>EXTERNAL</auth>\n\
                 <policy context=\"default\">\n\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/>\n\
                 <allow eavesdrop=\"true\"/>\n\
                 <allow own=\"*\"/>\n\
                 </policy>\n\
                 </busconfig>\n",
                root.join("bus").display()
            ),
        )
        .expect("write the configuration of the bus");
        let mut bus = Command::new("dbus-daemon")
            .arg("--nofork")
            .arg("--print-address")
            .arg(format!("--config-file={}", configuration.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start a session bus: is `dbus-daemon` on the PATH?");
        // It says where it listens once it does.
        let mut address = String::new();
        BufReader::new(bus.stdout.take().expect("the output of the bus"))
            .read_line(&mut address)
            .expect("read the address of the bus");
        let address = address.trim_end().to_owned();
        assert!(!address.is_empty(), "the session bus did not start");

        // Every signal of that bus, which are those of the icon.
        let (sender, changed) = mpsc::channel();
        let signals = zbus::blocking::connection::Builder::address(address.as_str())
            .expect("the address of the bus")
            .build()
            .expect("connect to the bus");
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .build();
        let signals = zbus::blocking::MessageIterator::for_match_rule(rule, &signals, None)
            .expect("listen to the signals of the bus");
        thread::spawn(move || {
            for signal in signals.map_while(Result::ok) {
                let member = signal.header().member().map(ToString::to_string);
                if sender.send(member.unwrap_or_default()).is_err() {
                    break;
                }
            }
        });

        let (register, registered) = mpsc::channel();
        Self {
            root,
            runtime_dir,
            bus,
            address,
            panel: None,
            registered,
            register,
            changed,
            ran,
        }
    }

    /// A session bus with a notification area.
    fn new() -> Self {
        let mut desktop = Self::without_a_panel();
        desktop.start_the_panel();
        desktop
    }

    fn start_the_panel(&mut self) {
        let watcher = Watcher {
            registered: self.register.clone(),
        };
        let panel = zbus::blocking::connection::Builder::address(self.address.as_str())
            .expect("the address of the bus")
            .method_timeout(PATIENCE)
            .serve_at("/StatusNotifierWatcher", watcher)
            .expect("serve the notification area")
            .name("org.kde.StatusNotifierWatcher")
            .expect("the name of the notification area")
            .build()
            .expect("connect the notification area to the bus");
        self.panel = Some(panel);
    }

    fn panel(&self) -> &zbus::blocking::Connection {
        self.panel.as_ref().expect("a notification area")
    }

    /// Starts the daemon of the directory, in the test process. It is the
    /// build of the `gypaete` that goes with the icon.
    fn start_daemon(&self) -> Daemon {
        Daemon::start(DaemonConfig {
            runtime_dir: self.runtime_dir.clone(),
            launcher: Arc::new(ThreadLauncher),
            program: self.root.join("bin/gypaete"),
            // Without the configuration of whoever runs the tests.
            git: Arc::new(
                GitCli::default()
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1"),
            ),
            data_dir: self.root.join("data"),
        })
        .expect("the daemon starts")
    }

    fn client(&self) -> Client {
        Client::connect(&self.runtime_dir.daemon_socket(), "test client", |_| {})
            .expect("connect to the daemon")
    }

    /// Starts a session that waits for input, and returns its name.
    fn start_session(&self, client: &Client) -> SessionId {
        let session = client
            .create_session(CreateSession {
                program: "sh".to_owned(),
                args: vec!["-c".to_owned(), "cat".to_owned()],
                cwd: "/".to_owned(),
                size: GridSize::new(40, 6),
                name: "fix_parser".to_owned(),
                ..CreateSession::default()
            })
            .expect("the session starts");
        session.id
    }

    /// Runs the program of the icon with `arguments`.
    fn run_tray(&self, arguments: &[&str]) -> Tray {
        self.run(&self.root.join("bin/gypaete-tray"), arguments)
    }

    /// Runs `program`, which is a program of the icon, with `arguments`.
    fn run(&self, program: &Path, arguments: &[&str]) -> Tray {
        let mut process = Command::new(program)
            .args(arguments)
            // Nothing of whoever runs the tests: neither their session bus
            // nor their Gypaete.
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("GYPAETE_RUNTIME_DIR", self.runtime_dir.path())
            .env("GYPAETE_DATA_DIR", self.root.join("data"))
            .env("GYPAETE_LOG", "info")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run the icon");
        let stderr = process.stderr.take().expect("the errors of the icon");
        let (sender, log) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                // Shown when the test fails.
                eprintln!("icon: {line}");
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Tray { process, log }
    }

    /// Waits for an icon to say that it is there, and returns its name on
    /// the bus.
    fn registration(&self) -> String {
        self.registered
            .recv_timeout(PATIENCE)
            .expect("an icon in the notification area")
    }

    /// Waits until `look` finds what it looks for. It looks again each
    /// time something on the bus says that it changed.
    fn wait_for<T>(&self, what: &str, look: impl Fn() -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            // What was said before this look is in it.
            while self.changed.try_recv().is_ok() {}
            if let Some(found) = look() {
                return found;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if self.changed.recv_timeout(left).is_err() {
                panic!("{what}: not seen after {PATIENCE:?}");
            }
        }
    }

    /// A property of the icon, or `None` while it cannot be read.
    fn property(&self, item: &str, name: &str) -> Option<OwnedValue> {
        let reply = self
            .panel()
            .call_method(
                Some(item),
                ITEM_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(ITEM, name),
            )
            .ok()?;
        reply.body().deserialize().ok()
    }

    fn text(&self, item: &str, name: &str) -> Option<String> {
        String::try_from(self.property(item, name)?).ok()
    }

    /// Waits until the icon is the drawing called `name`.
    fn wait_for_eye(&self, item: &str, name: &str) {
        self.wait_for(&format!("the icon {name}"), || {
            (self.text(item, "IconName")? == name).then_some(())
        });
    }

    /// The menu of the icon, or `None` while it cannot be read.
    fn menu(&self, item: &str) -> Option<Vec<Line>> {
        let reply = self
            .panel()
            .call_method(
                Some(item),
                MENU_PATH,
                Some(MENU),
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .ok()?;
        type Root = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
        let (_, (_, _, lines)): (u32, Root) = reply.body().deserialize().ok()?;
        Some(lines.iter().map(|line| Line::read(line)).collect())
    }

    /// Waits until the menu of the icon has these lines, named as
    /// [`named`] does.
    fn wait_for_menu(&self, item: &str, expected: &[&str]) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while self.changed.try_recv().is_ok() {}
            let menu = self.menu(item).map(|lines| named(&lines));
            if menu.as_deref().is_some_and(|menu| menu == expected) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if self.changed.recv_timeout(left).is_err() {
                panic!("the menu is {menu:#?}, and not {expected:#?}");
            }
        }
    }

    /// Clicks the line of the menu that has this label, wherever it is.
    fn click(&self, item: &str, label: &str) {
        fn find(lines: &[Line], label: &str) -> Option<i32> {
            lines.iter().find_map(|line| {
                if line.label == label && line.enabled {
                    Some(line.id)
                } else {
                    find(&line.lines, label)
                }
            })
        }
        let menu = self.menu(item).expect("the menu of the icon");
        let Some(line) = find(&menu, label) else {
            panic!("no line {label:?} to click in {:#?}", named(&menu));
        };
        // Without waiting for an answer: the icon can be gone before it
        // gives one, when that is what the line asks for.
        let click = zbus::Message::method_call(MENU_PATH, "Event")
            .and_then(|click| click.destination(item))
            .and_then(|click| click.interface(MENU))
            .and_then(|click| click.with_flags(zbus::message::Flags::NoReplyExpected))
            .and_then(|click| click.build(&(line, "clicked", Value::from(0i32), 0u32)))
            .expect("a click");
        self.panel().send(&click).expect("click the line");
    }

    /// Clicks the icon itself, as an area does that has not asked whether
    /// the icon is a menu and nothing else. Tells whether the icon took the
    /// click.
    fn click_the_icon(&self, item: &str) -> bool {
        self.panel()
            .call_method(Some(item), ITEM_PATH, Some(ITEM), "Activate", &(0i32, 0i32))
            .is_ok()
    }

    /// Says that the menu of the icon opens, as an area does when the icon
    /// is clicked on.
    fn open_the_menu(&self, item: &str) {
        self.panel()
            .call_method(Some(item), MENU_PATH, Some(MENU), "AboutToShow", &(0i32,))
            .expect("the menu opens");
    }

    /// Clicks on the icon until its eye is seen blinking, and waits for it
    /// to be `eye` again.
    fn blinks_from_and_to(&self, item: &str, eye: &str) {
        let blink = format!("{eye}-blink-");
        self.open_the_menu(item);
        self.wait_for("a blink", || {
            let name = self.text(item, "IconName")?;
            if let Some(step) = name.strip_prefix(&blink) {
                // It has a drawing, for the area to find.
                let drawing = format!("icons/{blink}{step}.svg");
                assert!(self.runtime_dir.path().join(drawing).exists());
                return Some(());
            }
            // Over before it was looked at, on a machine that is busy.
            self.open_the_menu(item);
            None
        });
        self.wait_for_eye(item, eye);
    }

    /// Waits for one of the scripts to say what it was run with.
    fn ran(&self) -> String {
        self.ran
            .recv_timeout(PATIENCE)
            .expect("a program started by the icon")
    }

    /// Opens a window in the test process: it is there for the icon until
    /// it is dropped, and what it is asked is received.
    fn open_a_window(&self) -> (WindowSocket, Receiver<WindowRequest>) {
        let (sender, asked) = mpsc::channel();
        let window = WindowSocket::open(&self.runtime_dir, move |request| {
            let _ = sender.send(request);
        })
        .expect("the window listens");
        (window, asked)
    }

    fn ran_nothing(&self) {
        if let Ok(line) = self.ran.try_recv() {
            panic!("nothing was to be started, and this was: {line}");
        }
    }

    /// What a script says when it is run for this directory with these
    /// arguments.
    fn says(&self, program: &str, arguments: &str) -> String {
        format!(
            "{program} {} {arguments}",
            self.runtime_dir.path().display()
        )
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.panel = None;
        let _ = self.bus.kill();
        let _ = self.bus.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Installs a Gypaete in the directory called `name` of `root`: the program
/// of the icon, which looks for the others next to itself, and scripts that
/// stand for those. Each says what it was run with, after `tag`.
fn install(root: &Path, name: &str, tag: &str) -> PathBuf {
    let bin = root.join(name);
    std::fs::create_dir_all(&bin).expect("create the directory of the programs");
    copy(
        Path::new(env!("CARGO_BIN_EXE_gypaete-tray")),
        &bin.join("gypaete-tray"),
    );
    let said = root.join("said");
    let said = said.display();
    script(
        &bin.join("gypaete-desktop"),
        // It ends at once, unless the test has it take its time.
        &format!(
            "echo \"{tag}window $GYPAETE_RUNTIME_DIR $*\" > {said}\n\
             while [ -e {slow} ]; do sleep 0.05; done\n",
            slow = root.join("slow").display()
        ),
    );
    // `gypaete daemon --replace` says `ready` once the daemon it starts
    // is, or why it could not take the place of the other one.
    script(
        &bin.join("gypaete"),
        &format!(
            "echo \"{tag}gypaete $GYPAETE_RUNTIME_DIR $*\" > {said}\n\
             if [ -e {refusal} ]; then echo 'the test said no'; exit 1; fi\n\
             echo ready\n",
            refusal = root.join("refusal").display()
        ),
    );
    bin
}

fn script(path: &Path, body: &str) {
    let text = path.with_extension("text");
    std::fs::write(&text, format!("#!/bin/sh\n{body}")).expect("write the script");
    copy(&text, path);
    let mut permissions = std::fs::metadata(path)
        .expect("the script is there")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("make the script a program");
}

/// Copies a file that is then run as a program. Not by this process: a
/// program cannot be run while anyone has it open to write to it, and what
/// another test starts at that time would have it so for a moment.
fn copy(from: &Path, to: &Path) {
    let copied = Command::new("cp")
        .arg(from)
        .arg(to)
        .status()
        .expect("run `cp`");
    assert!(copied.success(), "{} was not copied", from.display());
}

/// The program of the icon, running. It is ended with the test.
struct Tray {
    process: Child,
    /// What it writes to its standard error, line by line.
    log: Receiver<String>,
}

impl Tray {
    /// Waits for the program to end by itself.
    fn ended(mut self) -> ExitStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            // Its standard error is closed when it ends.
            let left = deadline.saturating_duration_since(Instant::now());
            match self.log.recv_timeout(left) {
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the icon is still there"),
            }
        }
        self.process.wait().expect("the icon ended")
    }

    /// Waits for a line of its log that contains `words`.
    fn said(&self, words: &str) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.log.recv_timeout(left) {
                Ok(line) if line.contains(words) => return,
                Ok(_) => {}
                Err(_) => panic!("the icon did not say {words:?}"),
            }
        }
    }

    fn is_running(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(None))
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn the_eye_follows_the_daemon_and_its_agents() {
    let desktop = Desktop::new();
    let tray = desktop.run_tray(&[]);
    let item = desktop.registration();

    // No daemon: the eye is closed, and the icon started none.
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    let drawings = desktop.runtime_dir.path().join("icons");
    assert_eq!(
        desktop.text(&item, "IconThemePath").as_deref(),
        drawings.to_str()
    );
    for drawing in [
        "gypaete-eye",
        "gypaete-eye-working",
        "gypaete-eye-busy",
        "gypaete-eye-attention",
        "gypaete-eye-asleep",
    ] {
        let drawing = drawings.join(format!("{drawing}.svg"));
        assert!(drawing.is_file(), "{} is missing", drawing.display());
    }
    // For a notification area that takes pixels: the six sizes.
    let pixels = desktop.property(&item, "IconPixmap").expect("the pixels");
    let pixels = Vec::<(i32, i32, Vec<u8>)>::try_from(pixels).expect("pixels");
    let sides: Vec<i32> = pixels.iter().map(|(width, _, _)| *width).collect();
    assert_eq!(sides, [16, 22, 24, 32, 48, 64]);
    assert!(
        pixels
            .iter()
            .all(|(width, height, data)| width == height
                && data.len() == (width * width * 4) as usize)
    );
    assert_eq!(desktop.text(&item, "Id").as_deref(), Some("gypaete"));
    assert_eq!(desktop.text(&item, "Title").as_deref(), Some("Gypaete"));
    assert_eq!(desktop.text(&item, "Status").as_deref(), Some("Active"));
    desktop.wait_for_menu(
        &item,
        &[
            "[Gypaete is stopped.]",
            "---",
            "Open Gypaete",
            "Remove this icon",
        ],
    );
    assert!(!desktop.runtime_dir.daemon_socket().exists());

    // A daemon starts: the eye opens, without anyone telling the icon.
    let daemon = desktop.start_daemon();
    desktop.wait_for_eye(&item, "gypaete-eye");
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop Gypaete",
        ],
    );

    let client = desktop.client();
    let session = desktop.start_session(&client);
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop the session and Gypaete",
        ],
    );
    assert_eq!(
        desktop.text(&item, "IconName").as_deref(),
        Some("gypaete-eye")
    );

    // Its agent waits for the user: the eye opens wide, and the
    // session has its line.
    let waits = AgentEvent::new(AgentEventKind::Blocked).detail("Bash: run_the_tests");
    gypaete_client::report(
        &desktop.runtime_dir.daemon_socket(),
        "test hook",
        &session,
        waits,
        PATIENCE,
    )
    .expect("the daemon takes the report in");
    desktop.wait_for_eye(&item, "gypaete-eye-attention");
    assert_eq!(
        desktop.text(&item, "Status").as_deref(),
        Some("NeedsAttention")
    );
    // An underscore is doubled for the menu, which shows one.
    let line = "fix__parser waits: Bash: run__the__tests";
    desktop.wait_for_menu(
        &item,
        &[
            line,
            "---",
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop the session and Gypaete",
        ],
    );

    // A click on that line opens the window on that session, and "Open
    // Gypaete" opens the window.
    desktop.click(&item, line);
    assert_eq!(
        desktop.ran(),
        desktop.says("window", &format!("--session {session}"))
    );
    tray.said(ENDED);
    desktop.click(&item, "Open Gypaete");
    assert_eq!(desktop.ran(), desktop.says("window", ""));

    // A click on the icon itself opens that menu and no window: the icon
    // says so to an area that asks, and takes no click from one that does
    // not.
    let is_a_menu = desktop
        .property(&item, "ItemIsMenu")
        .and_then(|value| bool::try_from(value).ok());
    assert_eq!(is_a_menu, Some(true));
    assert!(!desktop.click_the_icon(&item));
    desktop.ran_nothing();

    // The agent goes on: nothing waits any more.
    gypaete_client::report(
        &desktop.runtime_dir.daemon_socket(),
        "test hook",
        &session,
        AgentEvent::new(AgentEventKind::TurnStarted),
        PATIENCE,
    )
    .expect("the daemon takes the report in");
    desktop.wait_for_eye(&item, "gypaete-eye-working");

    // The daemon stops, and the session goes on: the eye closes, and the
    // icon starts no daemon. It opens again with the next one,
    // whose agent still works.
    drop(client);
    drop(daemon);
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    assert!(!desktop.runtime_dir.daemon_socket().exists());
    let daemon = desktop.start_daemon();
    desktop.wait_for_eye(&item, "gypaete-eye-working");
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop the session and Gypaete",
        ],
    );
    desktop.ran_nothing();

    desktop
        .client()
        .close_session(&session)
        .expect("the session ends");
    drop(daemon);
}

#[test]
fn everything_stops_from_the_menu() {
    let desktop = Desktop::new();

    // With nothing to stop, the icon is all there is to remove.
    let tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    desktop.click(&item, "Remove this icon");
    assert!(tray.ended().success());

    // As the program of the daemon does: it serves until it is asked to
    // stop.
    let daemon = desktop.start_daemon();
    let serving = thread::spawn(move || daemon.wait());
    let client = desktop.client();
    desktop.start_session(&client);
    desktop.start_session(&client);
    drop(client);
    let tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop the 2 sessions and Gypaete",
        ],
    );

    // The sessions stop, the daemon too, and the icon goes with them.
    desktop.click(&item, "Stop the 2 sessions and Gypaete");
    assert!(tray.ended().success());
    serving.join().expect("the daemon stopped");
    assert!(!desktop.runtime_dir.daemon_socket().exists());
    // Nothing is left running for the next daemon, which lists the
    // sessions as stopped: an icon that sees them has nothing to stop but
    // Gypaete itself.
    let daemon = desktop.start_daemon();
    let sessions = desktop.client().list_sessions().expect("the sessions");
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    assert!(
        sessions.iter().all(|session| session.stopped),
        "{sessions:?}"
    );
    let tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop Gypaete",
        ],
    );
    drop(tray);
    drop(daemon);
    desktop.ran_nothing();
}

#[test]
fn restarting_goes_on_in_the_build_that_is_installed() {
    let desktop = Desktop::new();
    let daemon = desktop.start_daemon();
    let mut tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye");

    // The program of the icon is run again where it was started from, and
    // it is that one which asks for a daemon of its build: after an
    // update, both are the new build.
    desktop.click(&item, "Restart Gypaete");
    assert_eq!(desktop.ran(), desktop.says("gypaete", "daemon --replace"));
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye");
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop Gypaete",
        ],
    );
    assert!(tray.is_running());

    // What could not be done is said in the menu, until something else is
    // asked for.
    std::fs::write(desktop.root.join("refusal"), "").expect("write");
    desktop.click(&item, "Restart Gypaete");
    assert_eq!(desktop.ran(), desktop.says("gypaete", "daemon --replace"));
    let item = desktop.registration();
    let refused = desktop.wait_for("what could not be done", || {
        let first = desktop.menu(&item)?.into_iter().next()?;
        (!first.enabled).then_some(first.label)
    });
    assert!(
        refused.starts_with("Gypaete was not restarted: ") && refused.contains("the test said no"),
        "{refused}"
    );
    desktop.click(&item, "Open Gypaete");
    assert_eq!(desktop.ran(), desktop.says("window", ""));
    desktop.wait_for_menu(
        &item,
        &[
            "Open Gypaete",
            "Restart Gypaete",
            "Stop everything",
            "  Stop Gypaete",
        ],
    );
    assert!(tray.is_running());
    drop(daemon);
}

#[test]
fn the_menu_hides_the_window_that_is_open_and_opens_one_when_there_is_none() {
    let desktop = Desktop::new();
    // A window that crashed left its socket: it is not one that is open.
    let crashed = desktop.runtime_dir.windows().join("1-0.sock");
    drop(std::os::unix::net::UnixListener::bind(&crashed).expect("listen"));
    // One that was there before the icon is.
    let (first, asked) = desktop.open_a_window();
    let daemon = desktop.start_daemon();
    let session = desktop.start_session(&desktop.client());
    let _tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    let menu = |line: &'static str| {
        [
            line,
            "Restart Gypaete",
            "Stop everything",
            "  Stop the session and Gypaete",
        ]
    };
    desktop.wait_for_menu(&item, &menu("Hide Gypaete"));
    assert!(!crashed.exists());

    // It closes when it is asked, and the menu says so once it has.
    desktop.click(&item, "Hide Gypaete");
    assert_eq!(asked.recv_timeout(PATIENCE), Ok(WindowRequest::Hide));
    drop(first);
    desktop.wait_for_menu(&item, &menu("Open Gypaete"));
    desktop.ran_nothing();

    // While one is on its way, no other is started. What is asked for
    // meanwhile is shown once it is there.
    gypaete_client::report(
        &desktop.runtime_dir.daemon_socket(),
        "test hook",
        &session,
        AgentEvent::new(AgentEventKind::Blocked),
        PATIENCE,
    )
    .expect("the daemon takes the report in");
    desktop.wait_for_eye(&item, "gypaete-eye-attention");
    std::fs::write(desktop.root.join("slow"), "").expect("write");
    desktop.click(&item, "Open Gypaete");
    assert_eq!(desktop.ran(), desktop.says("window", ""));
    desktop.click(&item, "Open Gypaete");
    desktop.click(&item, "fix__parser waits for you");
    // Each click is taken in before the menu is read again.
    desktop.menu(&item).expect("the menu");
    let (second, asked) = desktop.open_a_window();
    let show = WindowRequest::Show(Some(session));
    assert_eq!(asked.recv_timeout(PATIENCE).as_ref(), Ok(&show));
    let with_a_line = |line: &'static str| {
        let mut lines = vec!["fix__parser waits for you", "---"];
        lines.extend(menu(line));
        lines
    };
    desktop.wait_for_menu(&item, &with_a_line("Hide Gypaete"));

    // The line of a session leads the window that is open to it. With two,
    // it is the one that was opened last, and both are hidden.
    let (third, asked_third) = desktop.open_a_window();
    desktop.wait_for("both windows are known", || {
        desktop.click(&item, "fix__parser waits for you");
        let _ = asked.recv_timeout(Duration::from_millis(100));
        desktop.open_the_menu(&item);
        asked_third.try_recv().ok()
    });
    desktop.click(&item, "Hide Gypaete");
    for asked in [&asked, &asked_third] {
        loop {
            let request = asked.recv_timeout(PATIENCE).expect("asked to hide");
            if request == WindowRequest::Hide {
                break;
            }
            assert_eq!(request, show);
        }
    }
    drop(second);
    desktop.wait_for_menu(&item, &with_a_line("Hide Gypaete"));
    drop(third);
    desktop.wait_for_menu(&item, &with_a_line("Open Gypaete"));
    desktop.ran_nothing();
    drop(daemon);
}

#[test]
fn one_icon_is_enough() {
    let desktop = Desktop::new();
    let _tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");

    // A second one for the same directory ends at once, and well: whoever
    // starts one does not have to know whether one is there.
    assert!(desktop.run_tray(&[]).ended().success());
    assert!(desktop.registered.try_recv().is_err());
    desktop.ran_nothing();

    // Asked to restart Gypaete first, it does that, and leaves the place
    // to the icon that is there.
    assert!(desktop.run_tray(&["--restart"]).ended().success());
    assert_eq!(desktop.ran(), desktop.says("gypaete", "daemon --replace"));
    assert!(desktop.registered.try_recv().is_err());
    assert_eq!(
        desktop.text(&item, "IconName").as_deref(),
        Some("gypaete-eye-asleep")
    );
}

#[test]
fn the_icon_is_the_build_of_the_window_opened_last() {
    let desktop = Desktop::new();
    let mut tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");

    // Another build of Gypaete is installed elsewhere, and its window is
    // opened. The icon it starts ends at once, as any second icon, and the
    // one that is there becomes that build: what its menu starts from then
    // on are the programs of that build.
    let next = install(&desktop.root, "next", "next ");
    let second = desktop.run(&next.join("gypaete-tray"), &[]);
    assert!(second.ended().success());
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    desktop.click(&item, "Open Gypaete");
    assert_eq!(desktop.ran(), desktop.says("next window", ""));
    tray.said(ENDED);
    assert!(tray.is_running());
    assert!(!desktop.runtime_dir.tray_next().exists());

    // The window of that build opened once more changes nothing.
    let second = desktop.run(&next.join("gypaete-tray"), &[]);
    assert!(second.ended().success());
    desktop.click(&item, "Open Gypaete");
    assert_eq!(desktop.ran(), desktop.says("next window", ""));
    assert!(desktop.registered.try_recv().is_err());
}

#[test]
fn the_icon_waits_for_a_notification_area() {
    let mut desktop = Desktop::without_a_panel();
    let mut tray = desktop.run_tray(&[]);

    // Nothing shows it, and it stays.
    tray.said("no notification area shows the icon");
    assert!(tray.is_running());

    desktop.start_the_panel();
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    assert!(tray.is_running());
}

#[test]
fn the_icon_leaves_with_the_session_bus() {
    let mut desktop = Desktop::new();
    let tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye-asleep");
    // Once it is all there: a bus that ends while the icon starts is one
    // the icon could not reach, which it says as it ends.
    tray.said("on the session bus");

    // The desktop session ends: nothing can show the icon, which does not
    // stay to keep the next one out.
    desktop.panel = None;
    desktop.bus.kill().expect("end the session bus");
    let status = tray.ended();
    assert!(status.success(), "{status:?}");
    let lock = File::options()
        .write(true)
        .open(desktop.runtime_dir.tray_lock())
        .expect("the lock of the icon");
    lock.try_lock().expect("the place of the icon is free");
}

#[test]
fn the_eye_blinks_when_the_icon_is_clicked_on() {
    let desktop = Desktop::new();
    let _daemon = desktop.start_daemon();
    let _tray = desktop.run_tray(&[]);
    let item = desktop.registration();
    desktop.wait_for_eye(&item, "gypaete-eye");
    desktop.blinks_from_and_to(&item, "gypaete-eye");

    // The user wants nothing that moves, and then does again: the window
    // writes it, and the icon reads it when it is about to blink.
    let settings = desktop.root.join("data/settings");
    std::fs::create_dir_all(desktop.root.join("data")).expect("create the data directory");
    std::fs::write(&settings, "frame own\nanimations off\n").expect("write the settings");
    while desktop.changed.try_recv().is_ok() {}
    desktop.open_the_menu(&item);
    thread::sleep(Duration::from_millis(300));
    let changed: Vec<String> = desktop.changed.try_iter().collect();
    assert!(!changed.contains(&"NewIcon".to_owned()), "{changed:?}");
    std::fs::write(&settings, "frame own\nanimations on\n").expect("write the settings");
    desktop.blinks_from_and_to(&item, "gypaete-eye");
}
