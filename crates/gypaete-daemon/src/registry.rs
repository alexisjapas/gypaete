//! The state of the daemon, and the one thread that owns it.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver as Inbox, SyncSender};
use std::thread;

use gypaete_host::HostConfig;
use gypaete_proto::local::RuntimeDir;
use gypaete_proto::{
    ClientMessage, ClientRequest, CreateSession, ErrorCode, ErrorReply, HostMessage, HostRequest,
    ServerEvent, ServerMessage, ServerReply, SessionId, SessionInfo,
};
use gypaete_term::EmulatorConfig;
use gypaete_term::pty::Command;

use crate::connection::{ClientLink, HostLink, connect_host};
use crate::launcher::{HostLauncher, Launch, Report};

/// What reaches the thread that owns the state.
pub(crate) enum Event {
    ClientConnected(ClientLink),
    ClientRequest {
        client: u64,
        message: ClientMessage,
    },
    ClientGone {
        client: u64,
    },
    /// The host of a session a client asked for is running.
    HostReady {
        host: HostLink,
        creator: Request,
    },
    LaunchFailed {
        creator: Request,
        message: String,
    },
    HostMessage {
        link: u64,
        session: SessionId,
        message: HostMessage,
    },
    HostGone {
        link: u64,
        session: SessionId,
    },
    Stop,
}

/// A request waiting for its reply: who asked, and under which identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    client: u64,
    id: u64,
}

struct Client {
    link: ClientLink,
    /// Wants to hear about sessions that appear, change and go away.
    subscribed: bool,
    /// The sessions it is attached to, with its subscription at each host.
    attached: HashMap<SessionId, u64>,
}

struct Session {
    info: SessionInfo,
    host: HostLink,
    /// The clients attached to the session, by subscription.
    subscriptions: HashMap<u64, Subscription>,
    /// The clients that asked to close the session and wait for it to end.
    closing: Vec<Request>,
}

impl Session {
    /// The clients attached to the session, each of them once.
    fn attached(&self) -> Vec<u64> {
        let mut clients: Vec<u64> = self
            .subscriptions
            .values()
            .map(|subscription| subscription.client)
            .collect();
        clients.sort_unstable();
        clients.dedup();
        clients
    }
}

struct Subscription {
    client: u64,
    /// The request for a frame that the host has not answered yet.
    waiting: Option<u64>,
}

pub(crate) struct Registry {
    directory: RuntimeDir,
    launcher: Arc<dyn HostLauncher>,
    events: SyncSender<Event>,
    clients: HashMap<u64, Client>,
    sessions: BTreeMap<SessionId, Session>,
    /// Shared with the threads that start hosts: each connection to a host
    /// has a number, so that what a replaced connection still sends can be
    /// told apart.
    next_link: Arc<AtomicU64>,
    next_subscription: u64,
    /// Peers found gone or stuck while handling an event, forgotten once the
    /// event is handled.
    lost_clients: Vec<u64>,
    lost_sessions: Vec<SessionId>,
}

impl Registry {
    pub(crate) fn new(
        directory: RuntimeDir,
        launcher: Arc<dyn HostLauncher>,
        events: SyncSender<Event>,
    ) -> Self {
        Self {
            directory,
            launcher,
            events,
            clients: HashMap::new(),
            sessions: BTreeMap::new(),
            next_link: Arc::new(AtomicU64::new(1)),
            next_subscription: 1,
            lost_clients: Vec::new(),
            lost_sessions: Vec::new(),
        }
    }

    pub(crate) fn next_link(&self) -> u64 {
        self.next_link.fetch_add(1, Ordering::Relaxed)
    }

    /// Takes charge of a session whose host was found running.
    pub(crate) fn adopt(&mut self, host: HostLink) {
        log::info!("found session {} running", host.info.id);
        self.insert(host);
    }

    fn insert(&mut self, host: HostLink) -> SessionInfo {
        let info = host.info.clone();
        let session = Session {
            info: info.clone(),
            host,
            subscriptions: HashMap::new(),
            closing: Vec::new(),
        };
        if let Some(replaced) = self.sessions.insert(info.id.clone(), session) {
            replaced.host.close();
        }
        info
    }

    pub(crate) fn run(mut self, inbox: &Inbox<Event>) {
        while let Ok(event) = inbox.recv() {
            match event {
                Event::ClientConnected(link) => {
                    let client = Client {
                        link,
                        subscribed: false,
                        attached: HashMap::new(),
                    };
                    self.clients.insert(client.link.id, client);
                }
                Event::ClientRequest { client, message } => {
                    let request = Request {
                        client,
                        id: message.id,
                    };
                    self.handle(request, message.request);
                }
                Event::ClientGone { client } => self.lost_clients.push(client),
                Event::HostReady { host, creator } => {
                    let info = self.insert(host);
                    self.reply(creator, ServerReply::Session(info.clone()));
                    self.announce(&ServerEvent::SessionAdded(info), Vec::new());
                }
                Event::LaunchFailed { creator, message } => {
                    self.fail(creator, ErrorCode::Failed, message);
                }
                Event::HostMessage {
                    link,
                    session,
                    message,
                } => {
                    if self.is_current(&session, link) {
                        self.handle_host(&session, message);
                    }
                }
                Event::HostGone { link, session } => {
                    if self.is_current(&session, link) {
                        self.lost_sessions.push(session);
                    }
                }
                Event::Stop => break,
            }
            self.forget_the_lost();
        }

        // Clients are hung up on. Hosts are only let go of: their sessions
        // keep running, for the next daemon to find.
        for client in self.clients.values() {
            client.link.close();
        }
        for session in self.sessions.values() {
            session.host.close();
        }
    }

    fn is_current(&self, session: &SessionId, link: u64) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|session| session.host.id() == link)
    }

    // ------------------------------------------------------------ Clients

    fn handle(&mut self, request: Request, body: ClientRequest) {
        match body {
            ClientRequest::ListSessions => {
                let mut sessions: Vec<SessionInfo> = self
                    .sessions
                    .values()
                    .map(|session| session.info.clone())
                    .collect();
                sessions.sort_by_key(|info| info.created_unix_ms);
                self.reply(request, ServerReply::Sessions(sessions));
            }
            ClientRequest::Subscribe => {
                if let Some(client) = self.clients.get_mut(&request.client) {
                    client.subscribed = true;
                }
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::CreateSession(create) => self.create(request, create),
            ClientRequest::Attach(id) => self.attach(request, &id),
            ClientRequest::Detach(id) => {
                self.detach(request.client, &id);
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::NextFrame(id) => self.next_frame(request, &id),
            ClientRequest::Input { session, input } => {
                self.send_to_host(&session, HostRequest::Input(input));
            }
            ClientRequest::Resize { session, resize } => {
                self.send_to_host(&session, HostRequest::Resize(resize));
            }
            ClientRequest::Scroll { session, lines } => {
                self.send_to_host(&session, HostRequest::Scroll { lines });
            }
            ClientRequest::CloseSession(id) => match self.sessions.get_mut(&id) {
                Some(session) => {
                    // Answered when the host is gone, so that whoever asked
                    // knows the session no longer exists.
                    session.closing.push(request);
                    self.send_to_host(&id, HostRequest::Close);
                }
                None => self.no_such_session(request, &id),
            },
            ClientRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", crate::SOFTWARE),
            ),
        }
    }

    fn create(&mut self, request: Request, create: CreateSession) {
        let cwd = if create.cwd.is_empty() {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| OsString::from("/")))
        } else {
            PathBuf::from(&create.cwd)
        };
        if !cwd.is_absolute() {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("{:?} is not an absolute path", create.cwd),
            );
            return;
        }

        let id = match self.allocate_id() {
            Ok(id) => id,
            Err(message) => {
                self.fail(request, ErrorCode::Failed, message);
                return;
            }
        };
        let Some(socket) = self.directory.host_socket(&id) else {
            return;
        };
        let launch = Launch {
            config: HostConfig {
                socket: socket.clone(),
                id,
                name: create.name,
                command: Command {
                    program: (!create.program.is_empty()).then(|| create.program.into()),
                    args: create.args.into_iter().map(OsString::from).collect(),
                    cwd: Some(cwd),
                    env: Vec::new(),
                },
                size: create.size,
                cell_pixels: create.cell_pixels,
                emulator: EmulatorConfig::default(),
            },
            env: (!create.env.is_empty()).then(|| {
                create
                    .env
                    .into_iter()
                    .map(|(name, value)| (name.into(), value.into()))
                    .collect()
            }),
        };

        // Starting a program takes time the other sessions must not wait
        // for: it happens on a thread, which reports back with an event.
        let launcher = Arc::clone(&self.launcher);
        let events = self.events.clone();
        let link = self.next_link();
        let spawned = thread::Builder::new()
            .name("gypaete-launch".to_owned())
            .spawn(move || {
                let failed = |message| Event::LaunchFailed {
                    creator: request,
                    message,
                };
                let connected = launcher
                    .launch(launch)
                    .and_then(|()| connect_host(&socket, link).map_err(|e| Report(&e).to_string()));
                match connected {
                    Ok((host, reader)) => {
                        // The session first, then what its host says of it.
                        let ready = Event::HostReady {
                            host,
                            creator: request,
                        };
                        if events.send(ready).is_ok() {
                            reader.start(&events);
                        }
                    }
                    Err(message) => {
                        let _ = events.send(failed(message));
                    }
                }
            });
        if let Err(error) = spawned {
            self.fail(
                request,
                ErrorCode::Failed,
                format!("failed to start a thread for the session: {error}"),
            );
        }
    }

    /// Returns an identifier that no session of this directory ever had.
    ///
    /// Identifiers are small numbers, convenient to type. The next one is
    /// kept in a file, so that a restarted daemon does not hand out again the
    /// identifier of a session that was closed under its predecessor.
    fn allocate_id(&mut self) -> Result<SessionId, String> {
        let path = self.directory.session_counter();
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(1);
        // Never below a session that is running, whatever the file says.
        let highest = self
            .sessions
            .keys()
            .filter_map(|id| id.as_str().parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let next = stored.max(highest + 1);
        std::fs::write(&path, (next + 1).to_string())
            .map_err(|error| format!("failed to write {}: {error}", path.display()))?;
        Ok(SessionId::new(next.to_string()))
    }

    fn attach(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.no_such_session(request, id);
            return;
        };
        let Some(client) = self.clients.get_mut(&request.client) else {
            return;
        };
        // Attaching again starts over: the next frame will be a whole screen.
        let subscription = self.next_subscription;
        self.next_subscription += 1;
        let previous = client.attached.insert(id.clone(), subscription);
        session.subscriptions.insert(
            subscription,
            Subscription {
                client: request.client,
                waiting: None,
            },
        );
        let info = session.info.clone();
        if let Some(previous) = previous {
            self.unsubscribe(id, previous);
        }
        self.reply(request, ServerReply::Session(info));
    }

    fn detach(&mut self, client: u64, id: &SessionId) {
        let subscription = self
            .clients
            .get_mut(&client)
            .and_then(|client| client.attached.remove(id));
        if let Some(subscription) = subscription {
            self.unsubscribe(id, subscription);
        }
    }

    /// Forgets a subscription, at the host too. A request for a frame that
    /// was waiting on it will not be answered by the host: it is answered
    /// here.
    fn unsubscribe(&mut self, id: &SessionId, subscription: u64) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let removed = session.subscriptions.remove(&subscription);
        self.send_to_host(id, HostRequest::Unsubscribe { subscription });
        if let Some(Subscription {
            client,
            waiting: Some(request),
        }) = removed
        {
            self.fail(
                Request {
                    client,
                    id: request,
                },
                ErrorCode::Invalid,
                "no longer attached to the session",
            );
        }
    }

    fn next_frame(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.no_such_session(request, id);
            return;
        };
        let subscription = self
            .clients
            .get(&request.client)
            .and_then(|client| client.attached.get(id).copied());
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };

        // One request at a time: a second one takes the place of the first.
        let replaced = state.waiting.replace(request.id);
        self.send_to_host(id, HostRequest::NextFrame { subscription });
        if let Some(replaced) = replaced {
            self.fail(
                Request {
                    client: request.client,
                    id: replaced,
                },
                ErrorCode::Invalid,
                "replaced by a newer request for a frame",
            );
        }
    }

    fn no_such_session(&mut self, request: Request, id: &SessionId) {
        self.fail(
            request,
            ErrorCode::NotFound,
            format!("there is no session {id}"),
        );
    }

    fn fail(&mut self, request: Request, code: ErrorCode, message: impl Into<String>) {
        self.reply(request, ServerReply::Error(ErrorReply::new(code, message)));
    }

    /// Answers a request, unless it did not ask for an answer.
    fn reply(&mut self, request: Request, reply: ServerReply) {
        if request.id == 0 {
            return;
        }
        self.send_to_client(
            request.client,
            ServerMessage::Reply {
                to: request.id,
                reply,
            },
        );
    }

    fn send_to_client(&mut self, client: u64, message: ServerMessage) {
        if let Some(found) = self.clients.get(&client)
            && !found.link.send(message)
        {
            self.lost_clients.push(client);
        }
    }

    /// Tells every client that subscribed, and the clients in `attached`,
    /// each of them once: whoever follows a session hears what happens to
    /// it, subscribed or not.
    fn announce(&mut self, event: &ServerEvent, attached: Vec<u64>) {
        let mut clients = attached;
        clients.extend(
            self.clients
                .values()
                .filter(|client| client.subscribed)
                .map(|client| client.link.id),
        );
        clients.sort_unstable();
        clients.dedup();
        for client in clients {
            self.send_to_client(client, ServerMessage::Event(event.clone()));
        }
    }

    // -------------------------------------------------------------- Hosts

    fn send_to_host(&mut self, id: &SessionId, request: HostRequest) {
        if let Some(session) = self.sessions.get(id)
            && !session.host.send(request)
        {
            self.lost_sessions.push(id.clone());
        }
    }

    fn handle_host(&mut self, id: &SessionId, message: HostMessage) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        match message {
            HostMessage::Info(info) => {
                // A host speaks for its own session and no other.
                if info.id != *id {
                    return;
                }
                session.info = info.clone();
                let attached = session.attached();
                self.announce(&ServerEvent::SessionChanged(info), attached);
            }
            HostMessage::Frame {
                subscription,
                frame,
            } => {
                let waiting = session
                    .subscriptions
                    .get_mut(&subscription)
                    .and_then(|state| Some((state.client, state.waiting.take()?)));
                if let Some((client, request)) = waiting {
                    self.reply(
                        Request {
                            client,
                            id: request,
                        },
                        ServerReply::Frame(frame),
                    );
                }
            }
            HostMessage::Bell => self.tell_attached(id, ServerEvent::Bell),
            HostMessage::ClipboardStore(text) => {
                self.tell_attached(id, |session| ServerEvent::ClipboardStore {
                    session,
                    text: text.clone(),
                });
            }
            // From a newer host: nothing this version can do with it.
            HostMessage::Unknown => {}
        }
    }

    /// Tells the clients attached to a session.
    fn tell_attached(&mut self, id: &SessionId, event: impl Fn(SessionId) -> ServerEvent) {
        let Some(session) = self.sessions.get(id) else {
            return;
        };
        for client in session.attached() {
            self.send_to_client(client, ServerMessage::Event(event(id.clone())));
        }
    }

    // ------------------------------------------------------------ Cleanup

    /// Forgets the clients and the sessions that were found gone. Forgetting
    /// one can reveal that another is gone too, hence the loop.
    fn forget_the_lost(&mut self) {
        loop {
            if let Some(client) = self.lost_clients.pop() {
                self.forget_client(client);
            } else if let Some(session) = self.lost_sessions.pop() {
                self.forget_session(&session);
            } else {
                return;
            }
        }
    }

    fn forget_client(&mut self, id: u64) {
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        client.link.close();
        for (session, subscription) in client.attached {
            self.unsubscribe(&session, subscription);
        }
    }

    /// The host of a session is gone, and the session with it.
    fn forget_session(&mut self, id: &SessionId) {
        let Some(session) = self.sessions.remove(id) else {
            return;
        };
        session.host.close();
        let attached = session.attached();
        // Its socket is not touched: a host removes it when it ends, and if
        // this one is still alive behind a connection that broke, the socket
        // is how the next daemon finds it. What a killed host leaves behind
        // is removed when a daemon starts and finds nobody listening.

        for (_, subscription) in session.subscriptions {
            if let Some(client) = self.clients.get_mut(&subscription.client) {
                client.attached.remove(id);
            }
            if let Some(request) = subscription.waiting {
                self.no_such_session(
                    Request {
                        client: subscription.client,
                        id: request,
                    },
                    id,
                );
            }
        }
        for request in session.closing {
            self.reply(request, ServerReply::Ok);
        }
        self.announce(&ServerEvent::SessionRemoved(id.clone()), attached);
    }
}
