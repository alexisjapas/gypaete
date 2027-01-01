//! What the icon does: it follows the daemon of its directory and those of
//! the other computers, shows what it finds there, tells the user what they
//! are not looking at, and does what its menu is asked.
//!
//! Nothing is looked at again after a delay. The daemon reports what
//! changes, the kernel tells when the socket of a daemon or of a window
//! appears and when a window is no more, a window says what is looked at in
//! it, and the desktop tells what the user clicks: each is an event of one
//! loop. The one thing that comes with time is the eye that blinks.

mod others;

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_client::names::{Computer, computer_of};
use gypaete_client::{
    Client, ClientError, ClientEvent, LinkStatus, Notice, OwnProgram, Question, QuestionList,
    RUNTIME_DIR_VARIABLE, RuntimeDir, SessionId, SessionInfo, Subject, WindowLink, WindowRequest,
    WindowWord, animations_in, daemon_program, is_window_socket, settings_file, software,
    wait_for_starting_daemon, waits_for_an_answer, watch_link, window_program, window_sockets,
};

use self::others::{Others, Reached};
use crate::blinks::Blinks;
use crate::eye::Drawing;
use crate::news::AllNews;
use crate::notifications::{Notifications, Shown as Notification, Whereabouts};
use crate::notifier::{Notifier, Told};
use crate::shown::{self, Action, Build, Daemon, Shown};
use crate::{describe, eye, watch};

/// How the icon names itself to the daemon.
pub(crate) static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete-tray"));

/// What the program is given to replace the daemon by the one of its build
/// before it shows the icon: how "Restart Gypaete" goes on in the build
/// that is installed.
pub(crate) const RESTART_OPTION: &str = "--restart";

/// The variables that let a program take the focus when it starts, once:
/// those this program was started with are used up.
const ACTIVATION_VARIABLES: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

/// How long a window that was started is taken to be on its way, when it
/// neither says that it is open nor ends: another one can be opened then.
const ON_ITS_WAY: Duration = Duration::from_secs(10);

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
    /// What the link to the other computers says of itself; `None` when none
    /// runs.
    Link(Option<LinkStatus>),
    /// The connection of this number to another computer was made, or could
    /// not be.
    Reached(u64, Box<Result<Reached, ClientError>>),
    /// The daemon of another computer reported something on the connection
    /// of this number.
    Elsewhere(u64, Box<ClientEvent>),
    /// What agents ask on the other computer of this connection.
    AskedElsewhere(u64, Option<Vec<Question>>),
    /// Another icon was started for the directory, and left the path of its
    /// program.
    Next,
    /// The socket of a window appeared: the window is open.
    WindowOpened(PathBuf),
    /// The window of this number says something.
    WindowSaid(u64, WindowWord),
    /// The window of this number is no more.
    WindowClosed(u64),
    /// The program of the window that was started under this number ended.
    WindowEnded(u64),
    /// The desktop told something of the icon.
    Desktop(Told),
    /// The user clicked on a notification of this session. With it comes
    /// what lets a window take the focus, if the desktop gave it.
    Clicked(SessionId, Option<String>),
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
    /// What agents ask the user and is not answered.
    questions: Vec<Question>,
    build: Build,
}

/// A window that is open.
struct OpenWindow {
    /// Tells it from the others, and from one that closed.
    number: u64,
    socket: PathBuf,
    link: WindowLink,
    /// The session its user is looking at.
    looks_at: Option<SessionId>,
    /// Those whose questions its user is shown in it.
    shows_questions_of: Vec<SessionId>,
    /// It did not say what is looked at in it: it is of a build that tells
    /// the user what happens by itself.
    tells_by_itself: bool,
}

/// A window that was started and is not open yet.
struct Opening {
    number: u64,
    since: Instant,
    /// The session that was asked for since, to show once it is open.
    then: Option<SessionId>,
}

struct Tray {
    directory: RuntimeDir,
    own: Option<OwnProgram>,
    events: Sender<Event>,
    /// `None` while no daemon runs.
    daemon: Option<Connected>,
    /// The other computers, and what the icon knows of them.
    others: Others,
    /// What the user was told, and what is news to them.
    news: AllNews,
    notifications: Notifications,
    /// How many connections were tried: what one of them still reports
    /// after it was given up is told apart by its number.
    connections: u64,
    /// The windows that are open, the one opened last at the end.
    windows: Vec<OpenWindow>,
    opening: Option<Opening>,
    /// How many windows were met or started.
    numbered: u64,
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

    let windows = directory.windows();
    let (opened, appeared_in) = (events.clone(), windows.clone());
    watch::appearances(&windows, move |name| {
        if is_window_socket(name) {
            let _ = opened.send(Event::WindowOpened(appeared_in.join(name)));
        }
    })
    .map_err(|error| format!("cannot watch {}: {error}", windows.display()))?;

    // What the program that ran in this process before knew, if it was
    // this one: before anything can have it run again.
    let (news, shown) = take_memory(&directory);
    // Before the icon is there: once it is, the end of the bus is not
    // missed, and a bus that cannot be reached shows no icon at all.
    let (clicked, gone) = (events.clone(), events.clone());
    let notifications = Notifications::start(
        shown,
        move |session, token| {
            let _ = clicked.send(Event::Clicked(session, token));
        },
        move || {
            let _ = gone.send(Event::BusGone);
        },
    )?;

    let mut tray = Tray {
        directory,
        own,
        events: events.clone(),
        daemon: None,
        others: Others::default(),
        news,
        notifications,
        connections: 0,
        windows: Vec::new(),
        opening: None,
        numbered: 0,
        failure,
        leaving: false,
        bus_gone: false,
        area: true,
        blinks: Blinks::default(),
    };
    tray.give_way();
    // The windows first: what they told and what is looked at in them is
    // known when the sessions are.
    for socket in window_sockets(&tray.directory) {
        tray.window_opened(&socket);
    }
    tray.connect();
    // The other computers after this one, which never waits for them.
    let said = events.clone();
    if let Err(error) = watch_link(&tray.directory, move |status| {
        let _ = said.send(Event::Link(status));
    }) {
        log::warn!("the other computers are not followed: {error}");
    }

    let told = events;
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
        tray.notifications.take_all_back();
        tray.notifications.settle();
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

/// What agents ask the user on `computer` and is not answered, named by it.
/// `None` from a daemon that cannot tell, as one that is older than the
/// request.
fn open_questions(client: &Client, computer: &Computer) -> Option<Vec<Question>> {
    match client.list_questions() {
        Ok(mut list) => {
            computer.name_questions(&mut list);
            let QuestionList { mut questions, .. } = list;
            questions.retain(Question::is_open);
            Some(questions)
        }
        Err(error) => {
            if !error.is_unsupported() {
                log::warn!("cannot tell what is asked: {}", describe(&error));
            }
            None
        }
    }
}

/// Whether the user lets things move, which they choose in the window. Read
/// when the eye is about to blink, and at no other time.
fn may_move() -> bool {
    // Without the file, nothing was chosen.
    std::fs::read_to_string(settings_file()).map_or(true, |words| animations_in(&words))
}

/// What an icon leaves for the program that runs next in its process, as
/// lines of text. The number of the process comes first: left by another
/// one, which was to be run again and was not, it is from another time.
fn memory(news: &AllNews, shown: &[Notification]) -> String {
    let mut lines = vec![format!("{PROCESS} {}", std::process::id())];
    lines.extend(news.to_lines());
    lines.extend(shown.iter().filter_map(Notification::to_line));
    lines.push(String::new());
    lines.join("\n")
}

const PROCESS: &str = "process";

/// Takes what [`memory`] wrote, which is then no longer there.
fn take_memory(directory: &RuntimeDir) -> (AllNews, Vec<Notification>) {
    let file = directory.tray_memory();
    let written = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    let (mut news, mut shown) = (AllNews::default(), Vec::new());
    let mut lines = written.lines();
    if lines.next() == Some(&format!("{PROCESS} {}", std::process::id())) {
        for line in lines {
            match Notification::from_line(line) {
                Some(notification) => shown.push(notification),
                None => news.take_line(line),
            }
        }
    }
    (news, shown)
}

impl Tray {
    /// Tells the eye whether it is open where the user can see it.
    fn look(&mut self) {
        let seen = self.area && (self.daemon.is_some() || self.others.any_answers());
        self.blinks.seen(seen, Instant::now());
    }

    fn shown(&self) -> Shown {
        let daemon = match &self.daemon {
            None => Daemon::Absent,
            Some(daemon) => Daemon::Running {
                sessions: &daemon.sessions,
                questions: &daemon.questions,
                build: daemon.build,
            },
        };
        shown::shown(
            daemon,
            &self.others.shown(),
            !self.windows.is_empty(),
            self.failure.as_deref(),
        )
    }

    /// What the icon knows of the daemon of a computer that answers, `None`
    /// being this one.
    fn connected(&self, computer: Option<&str>) -> Option<&Connected> {
        match computer {
            None => self.daemon.as_ref(),
            Some(name) => self.others.connected(name),
        }
    }

    fn connected_mut(&mut self, computer: Option<&str>) -> Option<&mut Connected> {
        match computer {
            None => self.daemon.as_mut(),
            Some(name) => self.others.connected_mut(name),
        }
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
        let connected = Client::connect(&self.directory.daemon_socket(), &SOFTWARE, on_event)
            .and_then(|client| {
                // In this order: a session that appears in between is in
                // both the list and the events, which is harmless; the
                // other way round it would be in neither.
                client.subscribe()?;
                let sessions = client.list_sessions()?;
                let questions = open_questions(&client, &Computer::here());
                Ok((client, sessions, questions))
            });
        let (client, sessions, questions) = match connected {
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
            questions: Vec::new(),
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
        let here = Computer::here();
        self.catch_up(&here);
        if let Some(questions) = questions {
            self.asked_of_the_user(&here, questions);
        }
    }

    /// Takes in the questions that are open on a computer: tells the user of
    /// those that are new, and takes back those that are answered.
    fn asked_of_the_user(&mut self, computer: &Computer, questions: Vec<Question>) {
        let Some(daemon) = self.connected_mut(computer.name()) else {
            return;
        };
        let sessions = daemon.sessions.clone();
        daemon.questions.clone_from(&questions);
        let news = self.news.of(computer.name()).asked(&questions, &sessions);
        self.notifications.keep_questions(computer.name(), |id| {
            questions.iter().any(|question| question.id == id)
        });
        for notice in news {
            if let Some(session) = sessions.iter().find(|known| known.id == notice.session) {
                self.tell(notice, session);
            }
        }
    }

    /// Tells the user what happened in the sessions of a computer since they
    /// were last followed, and takes back what is over.
    fn catch_up(&mut self, computer: &Computer) {
        let Some(daemon) = self.connected(computer.name()) else {
            return;
        };
        let sessions = daemon.sessions.clone();
        let news = self.news.of(computer.name()).listed(&sessions);
        self.notifications.keep_those_of(computer.name(), |known| {
            sessions.iter().any(|session| session.id == *known)
        });
        for session in &sessions {
            self.notifications
                .keep(&session.id, |subject| subject.is_current(session));
        }
        for notice in news {
            if let Some(session) = sessions.iter().find(|known| known.id == notice.session) {
                self.tell(notice, session);
            }
        }
    }

    /// Tells the user, unless they are looking at the session, or are told
    /// by a window.
    fn tell(&self, notice: Notice, session: &SessionInfo) {
        let sees = |window: &OpenWindow| {
            window.tells_by_itself
                || match notice.subject {
                    Subject::Question(_) => window.shows_questions_of.contains(&session.id),
                    _ => window.looks_at.as_ref() == Some(&session.id),
                }
        };
        if self.windows.iter().any(sees) {
            return;
        }
        let Some(daemon) = self.connected(computer_of(session.id.as_str())) else {
            return;
        };
        let place = Whereabouts {
            client: daemon.client.clone(),
            repository: session.repository.clone(),
            worktree: session.worktree.clone(),
        };
        let notice = if waits_for_an_answer(session, &daemon.questions) {
            notice.but_waits()
        } else {
            notice
        };
        self.notifications.show(notice, place);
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
            let error = self.become_program(&program, &[]);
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
        let error = self.become_program(own.path(), arguments);
        format!("cannot run {}: {error}", own.path().display())
    }

    /// Runs `program` in the place of this process, and leaves it what the
    /// user was told. Returns only if that could not be done.
    fn become_program(&self, program: &Path, arguments: &[&str]) -> std::io::Error {
        let memory = memory(&self.news, &self.notifications.settle());
        let file = self.directory.tray_memory();
        if let Err(error) = std::fs::write(&file, memory) {
            log::warn!("the next icon does not know what the user was told: {error}");
        }
        let error = Command::new(program).args(arguments).exec();
        let _ = std::fs::remove_file(&file);
        error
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
            Event::Link(status) => self.link_said(status),
            Event::Reached(number, reached) => self.reached(number, *reached),
            Event::Elsewhere(number, event) => self.heard_elsewhere(number, *event),
            Event::AskedElsewhere(number, questions) => self.asked_elsewhere(number, questions),
            Event::WindowOpened(socket) => self.window_opened(&socket),
            Event::WindowSaid(number, word) => self.window_said(number, word),
            Event::WindowClosed(number) => self.window_closed(number),
            Event::WindowEnded(number) => {
                log::info!("the program of a window ended");
                if self
                    .opening
                    .as_ref()
                    .is_some_and(|opening| opening.number == number)
                {
                    self.opening = None;
                }
            }
            Event::Desktop(Told::Asked(action, token)) => return self.asked(action, token),
            Event::Clicked(session, token) => {
                return self.asked(Action::Open(Some(session)), token);
            }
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

    /// The daemon of a computer reported a session, new or changed.
    fn session_reported(&mut self, computer: &Computer, mut info: SessionInfo) {
        computer.name_session(&mut info);
        // `None` for what was said before the sessions were listed.
        if let Some(news) = self.news.of(computer.name()).reported(&info) {
            self.notifications
                .keep(&info.id, |subject| subject.is_current(&info));
            for notice in news {
                self.tell(notice, &info);
            }
        }
        if let Some(daemon) = self.connected_mut(computer.name()) {
            match daemon.sessions.iter_mut().find(|known| known.id == info.id) {
                Some(known) => *known = info,
                None => daemon.sessions.push(info),
            }
        }
    }

    /// The daemon of a computer has a session no more.
    fn session_removed(&mut self, computer: &Computer, session: &SessionId) {
        let session = computer.session(session);
        self.news.of(computer.name()).removed(&session);
        self.notifications.keep(&session, |_| false);
        if let Some(daemon) = self.connected_mut(computer.name()) {
            daemon.sessions.retain(|known| known.id != session);
        }
    }

    /// What the daemon reported.
    fn heard(&mut self, event: ClientEvent) -> Flow {
        let here = Computer::here();
        match event {
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                self.session_reported(&here, info);
            }
            // Never asked for: the icon does not show it.
            ClientEvent::Activity(_) => {}
            ClientEvent::SessionRemoved(session) => self.session_removed(&here, &session),
            ClientEvent::QuestionsChanged => {
                let client = self.daemon.as_ref().map(|daemon| &daemon.client);
                if let Some(questions) = client.and_then(|client| open_questions(client, &here)) {
                    self.asked_of_the_user(&here, questions);
                }
            }
            ClientEvent::WorktreesChanged
            | ClientEvent::AgentsChanged
            | ClientEvent::UsageChanged
            | ClientEvent::MainsChanged(_)
            | ClientEvent::MergedTogether(_) => {}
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

    /// A window is open, or was: what one that crashed left is not one.
    fn window_opened(&mut self, socket: &Path) {
        // Both found there and told of, when it opened in between.
        if self.windows.iter().any(|open| open.socket == socket) {
            return;
        }
        self.numbered += 1;
        let (number, events) = (self.numbered, self.events.clone());
        let said = events.clone();
        let link = WindowLink::connect(
            socket,
            move |word| {
                let _ = said.send(Event::WindowSaid(number, word));
            },
            move || {
                let _ = events.send(Event::WindowClosed(number));
            },
        );
        let (link, greeting) = match link {
            Ok(met) => met,
            Err(error) => {
                log::info!("no window on {}: {error}", socket.display());
                return;
            }
        };
        if let Some(session) = self.opening.take().and_then(|opening| opening.then)
            && let Err(error) = link.ask(&WindowRequest::Show(Some(session)))
        {
            log::info!("the window that opened closed at once: {error}");
        }
        self.windows.push(OpenWindow {
            number,
            socket: socket.to_owned(),
            link,
            looks_at: None,
            shows_questions_of: Vec::new(),
            tells_by_itself: true,
        });
        for word in greeting {
            self.window_said(number, word);
        }
    }

    fn window_said(&mut self, number: u64, word: WindowWord) {
        match word {
            WindowWord::Told(session, subject) => self.news.told_by_a_window(session, subject),
            WindowWord::ShowsQuestionsOf(sessions) => {
                for session in &sessions {
                    self.notifications
                        .keep(session, |subject| !matches!(subject, Subject::Question(_)));
                }
                if let Some(window) = self.windows.iter_mut().find(|open| open.number == number) {
                    window.shows_questions_of = sessions;
                }
            }
            WindowWord::LooksAt(session) => {
                // They see there what they were told.
                if let Some(session) = &session {
                    self.notifications
                        .keep(session, |subject| matches!(subject, Subject::Question(_)));
                }
                if let Some(window) = self.windows.iter_mut().find(|open| open.number == number) {
                    window.looks_at = session;
                    window.tells_by_itself = false;
                }
            }
        }
    }

    fn window_closed(&mut self, number: u64) {
        let Some(at) = self.windows.iter().position(|open| open.number == number) else {
            return;
        };
        // Only a window that did not end well left its socket.
        let _ = std::fs::remove_file(self.windows.remove(at).socket);
    }

    /// Shows the window, on `session` if one is named: the one that is
    /// open, the one on its way, or else a new one. There is never a second
    /// one from here.
    fn open(&mut self, session: Option<SessionId>, token: Option<String>) {
        if let Some(window) = self.windows.last() {
            match window.link.ask(&WindowRequest::Show(session.clone())) {
                Ok(()) => return,
                Err(error) => log::info!("the window is closing, another one opens: {error}"),
            }
        }
        if let Some(opening) = &mut self.opening
            && opening.since.elapsed() < ON_ITS_WAY
        {
            opening.then = session.or(opening.then.take());
            return;
        }

        self.numbered += 1;
        let (number, events) = (self.numbered, self.events.clone());
        let ended = move || {
            let _ = events.send(Event::WindowEnded(number));
        };
        match open_window(&self.directory, session.as_ref(), token, ended) {
            Ok(()) => {
                self.opening = Some(Opening {
                    number,
                    since: Instant::now(),
                    then: None,
                });
            }
            Err(reason) => self.failure = Some(format!("The window was not opened: {reason}")),
        }
    }

    /// What the user asked for in the menu.
    fn asked(&mut self, action: Action, token: Option<String>) -> Flow {
        self.failure = None;
        match action {
            Action::Open(session) => self.open(session, token),
            Action::Hide => {
                for window in &self.windows {
                    // One that cannot be asked is closing already.
                    if let Err(error) = window.link.ask(&WindowRequest::Hide) {
                        log::info!("a window was not asked to hide: {error}");
                    }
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
/// `token` it may take the focus of the desktop. Calls `ended` when the
/// program of the window ends.
fn open_window(
    directory: &RuntimeDir,
    session: Option<&SessionId>,
    token: Option<String>,
    ended: impl FnOnce() + Send + 'static,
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
            ended();
        });
    Ok(())
}
