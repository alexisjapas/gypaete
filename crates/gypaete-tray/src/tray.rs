//! What the icon does: it follows the daemon of its directory, shows what
//! it finds there, and does what its menu is asked.
//!
//! Nothing is looked at again after a delay. The daemon reports what
//! changes, the kernel tells when the socket of a daemon appears, and the
//! desktop tells what the user clicks: each is an event of one loop. The
//! one thing that comes with time is the eye that blinks.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Instant;

use gypaete_client::{
    Client, ClientEvent, OwnProgram, RUNTIME_DIR_VARIABLE, RuntimeDir, SessionId, SessionInfo,
    animations_in, daemon_program, settings_file, wait_for_starting_daemon, window_program,
};

use crate::blinks::Blinks;
use crate::eye::Drawing;
use crate::notifier::{self, Notifier, Told};
use crate::shown::{self, Action, Build, Daemon, Shown};
use crate::{describe, eye, watch};

/// How the icon names itself to the daemon.
const SOFTWARE: &str = concat!("gypaete-tray ", env!("CARGO_PKG_VERSION"));

/// What the program is given to replace the daemon by the one of its build
/// before it shows the icon: how "Restart Gypaete" goes on in the build
/// that is installed.
pub(crate) const RESTART_OPTION: &str = "--restart";

/// The variables that let a program take the focus when it starts, once:
/// those this program was started with are used up.
const ACTIVATION_VARIABLES: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

pub(crate) struct Config {
    pub(crate) directory: RuntimeDir,
    /// The program of this process as it was started, to start it again
    /// as another build. `None` when that could not be told.
    pub(crate) own: Option<OwnProgram>,
    /// What could not be done before the icon was there, to say in its
    /// menu.
    pub(crate) failure: Option<String>,
}

/// Something the icon has to take into account.
enum Event {
    /// The daemon reported something on the connection of this number.
    Daemon(u64, Box<ClientEvent>),
    /// The socket of a daemon appeared in the directory.
    Appeared,
    /// Another icon was started for the directory, and left the path of its
    /// program.
    Next,
    /// The desktop told something of the icon.
    Desktop(Told),
    /// What the user asked for could not be done.
    Failed(String),
    /// The session bus is no more: nothing can show the icon.
    BusGone,
}

/// Whether the icon stays after an event.
#[derive(PartialEq, Eq)]
enum Flow {
    Stay,
    Leave,
}

/// A daemon the icon is connected to, with what it knows of it.
struct Connected {
    client: Client,
    sessions: Vec<SessionInfo>,
    build: Build,
}

struct Tray {
    directory: RuntimeDir,
    own: Option<OwnProgram>,
    events: Sender<Event>,
    /// `None` while no daemon runs.
    daemon: Option<Connected>,
    /// How many connections were tried: what one of them still reports
    /// after it was given up is told apart by its number.
    connections: u64,
    /// What the last thing the user asked for could not do.
    failure: Option<String>,
    /// The daemon said that everything was asked to end: when it hangs up,
    /// the icon goes too.
    leaving: bool,
    /// The session bus is no more: there is nobody to tell that the icon
    /// leaves.
    bus_gone: bool,
    /// There is a notification area to show the icon.
    area: bool,
    blinks: Blinks,
}

/// Shows the icon and follows the daemon until the user removes the icon,
/// everything is asked to end, or the desktop session is over.
pub(crate) fn run(config: Config) -> Result<(), String> {
    let Config {
        directory,
        own,
        failure,
    } = config;
    let (events, inbox) = mpsc::channel();

    let drawings = directory.path().join("icons");
    eye::install(&drawings).map_err(|error| {
        format!(
            "cannot write the drawings of the icon in {}: {error}",
            drawings.display()
        )
    })?;

    // Before the first look for a daemon, and for what another icon left:
    // what comes after that look is told, and nothing is missed in between.
    let name = |path: PathBuf| path.file_name().map(|name| name.to_os_string());
    let socket = name(directory.daemon_socket());
    let next = name(directory.tray_next());
    let appeared = events.clone();
    watch::appearances(directory.path(), move |name| {
        let name = Some(OsString::from(name));
        if name == socket {
            let _ = appeared.send(Event::Appeared);
        } else if name == next {
            let _ = appeared.send(Event::Next);
        }
    })
    .map_err(|error| format!("cannot watch {}: {error}", directory.path().display()))?;

    let mut tray = Tray {
        directory,
        own,
        events: events.clone(),
        daemon: None,
        connections: 0,
        failure,
        leaving: false,
        bus_gone: false,
        area: true,
        blinks: Blinks::default(),
    };
    tray.give_way();
    tray.connect();

    // Before the icon is there: once it is, the end of the bus is not
    // missed, and a bus that cannot be reached shows no icon at all.
    let told = events.clone();
    notifier::when_the_bus_is_gone(move || {
        let _ = events.send(Event::BusGone);
    })?;
    let notifier = Notifier::start(
        tray.shown(),
        &drawings,
        Box::new(move |what| {
            let _ = told.send(Event::Desktop(what));
        }),
    )?;
    log::info!(
        "on the session bus, for {}",
        tray.directory.path().display()
    );

    let mut shown = tray.shown();
    let mut drawing = Drawing::at_rest(shown.eye);
    tray.look();
    loop {
        let now = Instant::now();
        let (was, drawn) = (shown, drawing);
        shown = tray.shown();
        drawing = Drawing::blinking(shown.eye, tray.blinks.closed(may_move, now));
        if shown != was || drawing != drawn {
            notifier.show(shown.clone(), drawing);
        }
        match wait(&inbox, tray.blinks.wakes(now)) {
            Next::Event(event) => {
                if tray.handle(event) == Flow::Leave {
                    break;
                }
                tray.look();
            }
            Next::Time => {}
            // Never: the icon holds a sender too.
            Next::Nothing => break,
        }
    }
    if !tray.bus_gone {
        notifier.stop();
    }
    Ok(())
}

/// What ended a wait.
enum Next {
    Event(Event),
    /// It is time to look at the eye.
    Time,
    Nothing,
}

/// Waits for something to happen, and no longer than until `wakes`.
fn wait(inbox: &Receiver<Event>, wakes: Option<Instant>) -> Next {
    let Some(wakes) = wakes else {
        return inbox.recv().map_or(Next::Nothing, Next::Event);
    };
    match inbox.recv_timeout(wakes.saturating_duration_since(Instant::now())) {
        Ok(event) => Next::Event(event),
        Err(RecvTimeoutError::Timeout) => Next::Time,
        Err(RecvTimeoutError::Disconnected) => Next::Nothing,
    }
}

/// Whether the user lets things move, which they choose in the window. Read
/// when the eye is about to blink, and at no other time.
fn may_move() -> bool {
    // Without the file, nothing was chosen.
    std::fs::read_to_string(settings_file()).map_or(true, |words| animations_in(&words))
}

impl Tray {
    /// Tells the eye whether it is open where the user can see it.
    fn look(&mut self) {
        let seen = self.area && self.daemon.is_some();
        self.blinks.seen(seen, Instant::now());
    }

    fn shown(&self) -> Shown {
        let daemon = match &self.daemon {
            None => Daemon::Absent,
            Some(daemon) => Daemon::Running {
                sessions: &daemon.sessions,
                build: daemon.build,
            },
        };
        shown::shown(daemon, self.failure.as_deref())
    }

    /// Connects to the daemon that runs, if one does. The icon starts
    /// none: it shows that Gypaete is stopped, and a daemon that was
    /// stopped stays so until the user opens a window.
    fn connect(&mut self) {
        self.daemon = None;
        // A daemon that starts has its socket before it listens there, and
        // one that takes the place of another has neither yet when that
        // other one hangs up. Either holds a lock until it is ready.
        if let Err(error) = wait_for_starting_daemon(&self.directory) {
            log::warn!("cannot wait for a daemon that starts: {error}");
        }

        self.connections += 1;
        let (connection, events) = (self.connections, self.events.clone());
        let on_event = move |event| {
            let _ = events.send(Event::Daemon(connection, Box::new(event)));
        };
        let connected = Client::connect(&self.directory.daemon_socket(), SOFTWARE, on_event)
            .and_then(|client| {
                // In this order: a session that appears in between is in
                // both the list and the events, which is harmless; the
                // other way round it would be in neither.
                client.subscribe()?;
                let sessions = client.list_sessions()?;
                Ok((client, sessions))
            });
        let (client, sessions) = match connected {
            Ok(connected) => connected,
            Err(error) => {
                if !error.is_not_running() {
                    log::warn!("cannot follow the daemon: {}", describe(&error));
                }
                // What that connection still reports is about nothing the
                // icon has: only the next daemon to appear is looked for.
                self.connections += 1;
                return;
            }
        };

        let program = daemon_program();
        let build = if client.daemon_replaced_build_of(&program) == Some(true) {
            Build::Successor
        } else if client.daemon_is_build_of(&program) == Some(false) {
            Build::Other
        } else {
            Build::Same
        };
        self.daemon = Some(Connected {
            client,
            sessions,
            build,
        });

        // A daemon of another build took the place of the build of this
        // icon. When that build, or a later one, is also where the icon
        // was started from, it takes the place of the icon too: whoever
        // replaced the daemon asked for the new build.
        if build == Build::Successor && self.own.as_ref().is_some_and(OwnProgram::was_replaced) {
            let reason = self.start_again(&[]);
            log::warn!("the icon stays the build that was replaced: {reason}");
        }
    }

    /// Another icon was started for the directory and found this one in its
    /// place. It left the path of its program: when that is another build
    /// than this one, this icon becomes it. The icon is then the build of
    /// the window that was opened last, which is the one that started it.
    fn give_way(&self) {
        let word = self.directory.tray_next();
        let Ok(program) = std::fs::read(&word) else {
            return;
        };
        // Taken: the program this becomes finds nothing to give way to.
        let _ = std::fs::remove_file(&word);
        let program = PathBuf::from(OsString::from_vec(program));
        let another = self
            .own
            .as_ref()
            .is_some_and(|own| own.is_another_build_than(&program));
        if another {
            let error = Command::new(&program).exec();
            log::warn!(
                "the icon stays the build it is: cannot run {}: {error}",
                program.display()
            );
        }
    }

    /// Runs the program this one was started as in the place of this
    /// process, which is the build that is installed there now. Returns
    /// only if that could not be done, with the reason.
    fn start_again(&self, arguments: &[&str]) -> String {
        let Some(own) = &self.own else {
            return "where this program is cannot be told".to_owned();
        };
        let error = Command::new(own.path()).args(arguments).exec();
        format!("cannot run {}: {error}", own.path().display())
    }

    fn handle(&mut self, event: Event) -> Flow {
        match event {
            Event::Appeared => {
                if self.daemon.is_none() {
                    self.connect();
                }
            }
            Event::Next => self.give_way(),
            Event::Daemon(connection, event) if connection == self.connections => {
                return self.heard(*event);
            }
            // From a connection that was given up.
            Event::Daemon(..) => {}
            Event::Desktop(Told::Asked(action, token)) => return self.asked(action, token),
            Event::Desktop(Told::Opened) => self.blinks.clicked(may_move, Instant::now()),
            Event::Desktop(Told::Area(area)) => self.area = area,
            Event::Failed(reason) => self.failure = Some(reason),
            Event::BusGone => {
                log::info!("the session bus is gone, and the icon with it");
                self.bus_gone = true;
                return Flow::Leave;
            }
        }
        Flow::Stay
    }

    /// What the daemon reported.
    fn heard(&mut self, event: ClientEvent) -> Flow {
        match event {
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                if let Some(daemon) = &mut self.daemon {
                    match daemon.sessions.iter_mut().find(|known| known.id == info.id) {
                        Some(known) => *known = info,
                        None => daemon.sessions.push(info),
                    }
                }
            }
            ClientEvent::SessionRemoved(session) => {
                if let Some(daemon) = &mut self.daemon {
                    daemon.sessions.retain(|known| known.id != session);
                }
            }
            ClientEvent::WorktreesChanged | ClientEvent::AgentsChanged => {}
            ClientEvent::Quitting => self.leaving = true,
            ClientEvent::Disconnected => {
                if self.leaving {
                    return Flow::Leave;
                }
                // Stopped, replaced or lost: the next one is waited for if
                // it is on its way, and looked for.
                self.connect();
            }
        }
        Flow::Stay
    }

    /// What the user asked for in the menu.
    fn asked(&mut self, action: Action, token: Option<String>) -> Flow {
        self.failure = None;
        match action {
            Action::Open(session) => {
                if let Err(reason) = open_window(&self.directory, session.as_ref(), token) {
                    self.failure = Some(format!("The window was not opened: {reason}"));
                }
            }
            Action::Restart => {
                // The build that is installed takes over from here: it
                // replaces the daemon, and then shows the icon.
                let reason = self.start_again(&[RESTART_OPTION]);
                self.failure = Some(format!("Gypaete was not restarted: {reason}"));
            }
            Action::Quit => {
                let Some(daemon) = &self.daemon else {
                    // Nothing runs but this icon.
                    return Flow::Leave;
                };
                // Away from the loop: the daemon answers once the sessions
                // have ended. It says first that everything ends, and the
                // icon leaves when it hangs up.
                let (client, events) = (daemon.client.clone(), self.events.clone());
                let asking = thread::Builder::new()
                    .name("gypaete-tray-quit".to_owned())
                    .spawn(move || {
                        if let Err(error) = client.quit() {
                            let reason = if error.is_unsupported() {
                                "the daemon is too old to be asked. Restart Gypaete first"
                                    .to_owned()
                            } else {
                                describe(&error)
                            };
                            let _ = events
                                .send(Event::Failed(format!("Nothing was stopped: {reason}")));
                        }
                    });
                if let Err(error) = asking {
                    self.failure = Some(format!("Nothing was stopped: {error}"));
                }
            }
        }
        Flow::Stay
    }
}

/// Opens the window of the directory, on `session` if one is named. With
/// `token` it may take the focus of the desktop.
fn open_window(
    directory: &RuntimeDir,
    session: Option<&SessionId>,
    token: Option<String>,
) -> Result<(), String> {
    let program = window_program();
    let mut command = Command::new(&program);
    if let Some(session) = session {
        command.arg("--session").arg(session.as_str());
    }
    for used_up in ACTIVATION_VARIABLES {
        command.env_remove(used_up);
    }
    if let Some(token) = token {
        command.env(ACTIVATION_VARIABLES[0], token);
    }
    let mut window = command
        .env(RUNTIME_DIR_VARIABLE, directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // A group of its own: the window does not go when the icon does.
        .process_group(0)
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    // Collects the exit status when the window is closed before the icon
    // is gone.
    let _ = thread::Builder::new()
        .name("gypaete-tray-window-reaper".to_owned())
        .spawn(move || {
            let _ = window.wait();
        });
    Ok(())
}
