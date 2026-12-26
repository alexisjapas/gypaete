//! The link that runs (ADR 0050): one iroh endpoint, which lets the paired
//! computers in and joins their streams to the daemon of this computer, and
//! dials them for the clients of this computer, each of which has a socket
//! in the runtime directory that looks like the one of a daemon.
//!
//! The book of the paired computers is read again whenever it changes on
//! disk, and the link does at once what it says: a computer that is
//! forgotten is hung up on, and one that is paired gets its socket.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gypaete_proto::local::RuntimeDir;
use iroh::endpoint::{
    AfterHandshakeOutcome, ConnectError, ConnectOptions, ConnectingError, Connection,
    ConnectionError, EndpointHooks, Side, TransportErrorCode, VarInt, presets,
};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey, TransportAddr};
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};

use crate::book::{Book, Computer, Files, now};
use crate::bridge::{self, Daemon};
use crate::git::GIT_ALPN;
use crate::nearby::Near;
use crate::page::Pages;
use crate::pairing::{Peer, Window};

/// The protocol of two links: the client protocol, carried.
pub(crate) const LINK_ALPN: &[u8] = b"gypaete/link/1";
/// The same, compressed (ADR 0068). A computer that knows it answers with it
/// when it is offered, and both go on without it when one does not.
const SQUEEZED_LINK_ALPN: &[u8] = b"gypaete/link/2";
/// What this computer answers to, in the order it chooses when several are
/// offered.
const ANSWERED: [&[u8]; 5] = [
    SQUEEZED_LINK_ALPN,
    LINK_ALPN,
    GIT_ALPN,
    PAIR_ALPN,
    PAGE_ALPN,
];
/// The protocol of two links that are being paired.
pub(crate) const PAIR_ALPN: &[u8] = b"gypaete/pair/1";
/// The same without a line, asked of a computer whose page "Computers" is
/// shown (ADR 0067).
pub(crate) const PAGE_ALPN: &[u8] = b"gypaete/pair/2";

/// How long a computer is given to answer when it is dialed.
const DIAL_PATIENCE: Duration = Duration::from_secs(10);

/// How many addresses are kept of each computer, the last that worked first.
const KEPT_ADDRESSES: usize = 4;

/// The codes a link closes a connection with, which the other end tells in
/// words.
pub(crate) mod close {
    /// The key of the other end is not in the book.
    pub(crate) const NOT_PAIRED: u32 = 1;
    /// It was in the book, and was just forgotten.
    pub(crate) const FORGOTTEN: u32 = 2;
    /// The link stops.
    pub(crate) const STOPPING: u32 = 3;
    /// No pairing was asked for here, or another one is under way.
    pub(crate) const NOT_PAIRING: u32 = 4;
    /// Pairing is over, whatever came of it.
    pub(crate) const DONE: u32 = 5;
    /// The user disconnected the other end here (ADR 0062).
    pub(crate) const DISCONNECTED: u32 = 6;
    /// This computer went offline (ADR 0062).
    pub(crate) const OFFLINE: u32 = 7;
    /// No page "Computers" takes the request here (ADR 0067).
    pub(crate) const NOT_SHOWN: u32 = 8;
}

pub(crate) fn code(code: u32) -> VarInt {
    VarInt::from_u32(code)
}

/// Which way a connection was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// The other computer dialed this one.
    In,
    /// This computer dialed the other one.
    Out,
    /// For one fetch, whoever dialed: not one that clients go through.
    Git,
}

struct Tracked {
    key: PublicKey,
    way: Way,
    connection: Connection,
}

/// What the endpoint is bound as.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bound {
    /// Whether it lets other computers in.
    accepting: bool,
    /// Whether it listens on the local network, and announces itself
    /// there when it accepts.
    local_network: bool,
    addresses: Vec<SocketAddr>,
}

/// The computer that is asked to pair, and what takes its request in.
type Asking = (PublicKey, mpsc::Sender<(Peer, Value)>);

pub(crate) struct Link {
    pub(crate) runtime: RuntimeDir,
    pub(crate) files: Files,
    pub(crate) secret: SecretKey,
    /// The name this computer offers the others, which is its host name.
    pub(crate) host_name: String,
    pub(crate) daemon: Daemon,
    pub(crate) book: watch::Sender<Book>,
    /// Why the book could not be read the last time it was, if it could
    /// not: nobody is let in then.
    book_error: Mutex<Option<String>>,
    /// The pairing asked for on this computer, while it waits.
    pub(crate) window: Mutex<Option<Window>>,
    /// Whether a window is open, for the endpoint to accept pairing.
    pub(crate) pairing_open: watch::Sender<bool>,
    /// Whether two computers are talking to be paired: the endpoint is not
    /// bound again under them meanwhile.
    pub(crate) pairing_busy: watch::Sender<bool>,
    /// The pages "Computers" that are shown: this computer is seen, and can
    /// be asked to pair, meanwhile.
    pub(crate) pages: watch::Sender<Pages>,
    /// The computer that this one asks to pair, until it answers, and where
    /// to hand its own request over if it asks at the same time.
    pub(crate) asking: Mutex<Option<Asking>>,
    endpoint: watch::Sender<Option<(Bound, Endpoint)>>,
    /// Why the port could not be bound, when it could not.
    bind_error: Mutex<Option<String>>,
    /// The connection to each computer that was dialed, shared by the
    /// clients of this computer that reach it.
    outgoing: Mutex<HashMap<PublicKey, Arc<tokio::sync::Mutex<Option<Connection>>>>>,
    connections: Mutex<Vec<Tracked>>,
    /// What each computer that refused this one said, until it lets it in
    /// again: a computer that forgot this one may no longer accept anyone,
    /// and then only this tells why it does not answer.
    refusals: Mutex<HashMap<PublicKey, String>>,
    /// Where the paired computers heard on the local network say they are.
    pub(crate) nearby: Mutex<HashMap<PublicKey, Vec<SocketAddr>>>,
    /// The computers heard on the local network that can be asked to pair.
    pub(crate) pairable: Mutex<HashMap<PublicKey, Near>>,
    /// What this computer announces on the local network while it waits to
    /// be paired.
    announcing: Mutex<Option<String>>,
    /// What listens on the local network for the endpoint there is.
    listening: Mutex<Option<tokio::task::AbortHandle>>,
    /// Which build of the link this is, as the daemon says its own (ADR
    /// 0019): a client tells from it that another build is installed.
    build: Option<String>,
    /// Counts what changed in what the link says of itself.
    pub(crate) changed: watch::Sender<u64>,
    stopping: watch::Sender<bool>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Link {
    pub(crate) fn new(
        runtime: RuntimeDir,
        files: Files,
        secret: SecretKey,
        host_name: String,
        daemon: Daemon,
    ) -> Arc<Self> {
        let link = Arc::new(Self {
            runtime,
            files,
            secret,
            host_name,
            daemon,
            book: watch::Sender::new(Book::default()),
            book_error: Mutex::new(None),
            window: Mutex::new(None),
            pairing_open: watch::Sender::new(false),
            pairing_busy: watch::Sender::new(false),
            pages: watch::Sender::default(),
            asking: Mutex::new(None),
            endpoint: watch::Sender::new(None),
            bind_error: Mutex::new(None),
            outgoing: Mutex::new(HashMap::new()),
            connections: Mutex::new(Vec::new()),
            refusals: Mutex::new(HashMap::new()),
            nearby: Mutex::new(HashMap::new()),
            pairable: Mutex::new(HashMap::new()),
            announcing: Mutex::new(None),
            listening: Mutex::new(None),
            build: std::env::current_exe()
                .ok()
                .and_then(|program| gypaete_proto::local::build_of(&program)),
            changed: watch::Sender::new(0),
            stopping: watch::Sender::new(false),
        });
        link.reload();
        link
    }

    pub(crate) fn public(&self) -> PublicKey {
        self.secret.public()
    }

    /// Says that something the link tells of itself changed.
    pub(crate) fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Reads the book again. One that cannot be read lets nobody in, and
    /// is said why.
    pub(crate) fn reload(&self) {
        let book = match self.files.read() {
            Ok(book) => {
                *lock(&self.book_error) = None;
                book
            }
            Err(why) => {
                log::error!("{why}; no computer is let in until it can be read");
                *lock(&self.book_error) = Some(why);
                Book {
                    computers: Vec::new(),
                    ..Book::default()
                }
            }
        };
        if self.book.send_if_modified(|kept| {
            let changed = *kept != book;
            *kept = book;
            changed
        }) {
            self.bump();
        }
    }

    pub(crate) fn stop(&self) {
        self.stopping.send_replace(true);
    }

    pub(crate) async fn stopped(&self) {
        let mut stopping = self.stopping.subscribe();
        let _ = stopping.wait_for(|stop| *stop).await;
    }

    /// Runs the link until it is asked to stop.
    /// `ready` is called once the socket of each computer is there.
    pub(crate) async fn run(self: Arc<Self>, control: UnixListener, ready: impl FnOnce()) {
        let (sockets, there) = tokio::sync::oneshot::channel();
        tokio::spawn(Arc::clone(&self).keep_endpoint());
        tokio::spawn(Arc::clone(&self).keep_sockets(sockets));
        tokio::spawn(crate::control::serve(Arc::clone(&self), control));
        let _ = there.await;
        ready();
        self.stopped().await;
        log::info!("the link stops");
        // The other computers are told, rather than left to find out.
        self.stop_listening();
        let endpoint = self.endpoint.send_replace(None);
        for tracked in lock(&self.connections).drain(..) {
            tracked
                .connection
                .close(code(close::STOPPING), b"the link stops");
        }
        if let Some((_, endpoint)) = endpoint {
            let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.close()).await;
        }
        let _ = std::fs::remove_dir_all(self.runtime.computers());
        let _ = std::fs::remove_file(self.runtime.link_socket());
    }

    /// What the endpoint should be bound as, from the book and the pairing.
    /// Nothing while this computer is offline.
    fn wanted(&self) -> Option<Bound> {
        let book = self.book.borrow();
        if book.offline {
            return None;
        }
        let pages = self.pages.borrow();
        let paired = !book.computers.is_empty();
        let asked = *self.pairing_open.borrow();
        let accepting = (book.accepting && (paired || pages.listen())) || asked;
        // Paired with none, it has nobody to listen for but on its page.
        let listens = paired || asked || !pages.are_left();
        let port = if accepting { book.port } else { 0 };
        Some(Bound {
            accepting,
            local_network: book.local_network && listens,
            addresses: book.bind_addresses(port),
        })
    }

    /// Keeps the endpoint bound as the book and the pairing want it.
    async fn keep_endpoint(self: Arc<Self>) {
        let mut book = self.book.subscribe();
        let mut open = self.pairing_open.subscribe();
        let mut busy = self.pairing_busy.subscribe();
        let mut pages = self.pages.subscribe();
        let mut stopping = self.stopping.subscribe();
        loop {
            let wanted = self.wanted();
            let current = self
                .endpoint
                .borrow()
                .as_ref()
                .map(|(bound, _)| bound.clone());
            let is_busy = *busy.borrow_and_update();
            if current != wanted && !(is_busy && current.is_some()) {
                if let Some((_, old)) = self.endpoint.send_replace(None) {
                    // A computer that was forgotten is told so before the
                    // endpoint closes under it.
                    self.hang_up_on_strangers();
                    self.stop_listening();
                    old.close().await;
                    // Each connection holds the socket of the endpoint, and
                    // its port is not free before they are all gone.
                    self.let_go_of_connections().await;
                }
                let endpoint = match wanted {
                    None => {
                        log::info!("this computer is offline");
                        *lock(&self.bind_error) = None;
                        None
                    }
                    Some(wanted) => match self.bind(&wanted).await {
                        Ok(endpoint) => {
                            *lock(&self.bind_error) = None;
                            Some((wanted.clone(), endpoint))
                        }
                        Err(why) => {
                            log::error!("{why}");
                            *lock(&self.bind_error) = Some(why);
                            // This computer still reaches the others.
                            let dialing = Bound {
                                accepting: false,
                                local_network: wanted.local_network,
                                addresses: self.book.borrow().bind_addresses(0),
                            };
                            match self.bind(&dialing).await {
                                Ok(endpoint) => Some((dialing, endpoint)),
                                Err(why) => {
                                    log::error!("{why}");
                                    None
                                }
                            }
                        }
                    },
                };
                if let Some((bound, endpoint)) = &endpoint
                    && bound.accepting
                {
                    log::info!("accepting on {:?}", endpoint.bound_sockets());
                    tokio::spawn(Arc::clone(&self).accept(endpoint.clone()));
                }
                if let Some((bound, endpoint)) = &endpoint
                    && bound.local_network
                {
                    match crate::nearby::listen(&self, endpoint, bound.accepting) {
                        Ok(task) => *lock(&self.listening) = Some(task),
                        Err(why) => log::warn!("{why}"),
                    }
                }
                self.endpoint.send_replace(endpoint);
                if self.announcement().is_some() {
                    self.announce_again();
                }
                self.bump();
            }
            tokio::select! {
                _ = book.changed() => {}
                _ = open.changed() => {}
                _ = busy.changed() => {}
                _ = pages.changed() => {}
                _ = stopping.wait_for(|stop| *stop) => return,
            }
        }
    }

    /// Once the endpoint is closed: drops the connections kept to be used
    /// again, and waits for those that are followed to be let go of, which
    /// their closing tells at once. A bridged stream may hold one a little
    /// longer: the wait has an end.
    async fn let_go_of_connections(&self) {
        for slot in lock(&self.outgoing).values() {
            if let Ok(mut held) = slot.try_lock() {
                *held = None;
            }
        }
        let mut changed = self.changed.subscribe();
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            changed.wait_for(|_| lock(&self.connections).is_empty()),
        )
        .await;
    }

    fn stop_listening(&self) {
        if let Some(task) = lock(&self.listening).take() {
            task.abort();
        }
        lock(&self.nearby).clear();
        lock(&self.pairable).clear();
    }

    /// Has this computer announce `what` on the local network, with its
    /// key and addresses, or nothing more: while it waits to be paired, the
    /// line it shows (ADR 0062).
    pub(crate) fn announce(&self, what: Option<String>) {
        let before = std::mem::replace(&mut *lock(&self.announcing), what);
        if before != *lock(&self.announcing) {
            self.announce_again();
        }
    }

    /// What this computer announces now: the line it shows or, while its
    /// page is shown, its name.
    fn announcement(&self) -> Option<String> {
        let line = lock(&self.announcing).clone();
        line.or_else(|| {
            self.is_seen()
                .then(|| crate::nearby::page_shown(&self.host_name))
        })
    }

    /// Whether this computer lets others in, as its user chose.
    pub(crate) fn is_open(&self) -> bool {
        let book = self.book.borrow();
        book.accepting && !book.offline
    }

    /// Whether the others can see this computer and ask it to pair.
    fn is_seen(&self) -> bool {
        self.is_open() && self.pages.borrow().listen()
    }

    /// A page was opened or left, or takes no more requests.
    pub(crate) fn pages_changed(&self) {
        self.announce_again();
        self.bump();
    }

    fn announce_again(&self) {
        let endpoint = self
            .endpoint
            .borrow()
            .as_ref()
            .map(|(_, endpoint)| endpoint.clone());
        if let Some(endpoint) = endpoint {
            announce_on(&endpoint, self.announcement().as_deref());
        }
    }

    async fn bind(&self, bound: &Bound) -> Result<Endpoint, String> {
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(self.secret.clone())
            .clear_ip_transports()
            .hooks(Gate {
                book: self.book.subscribe(),
                pairing: self.pairing_open.subscribe(),
                pages: self.pages.subscribe(),
            });
        for address in &bound.addresses {
            builder = builder
                .bind_addr(*address)
                .map_err(|error| format!("cannot bind {address}: {error}"))?;
        }
        if bound.accepting {
            builder = builder.alpns(ANSWERED.map(<[u8]>::to_vec).to_vec());
        }
        builder.bind().await.map_err(|error| {
            let port = bound.addresses.first().map_or(0, SocketAddr::port);
            format!("cannot bind the port {port}: {error}")
        })
    }

    /// The endpoint, once there is one.
    pub(crate) async fn endpoint(&self) -> Result<Endpoint, String> {
        let mut endpoint = self.endpoint.subscribe();
        let found =
            tokio::time::timeout(Duration::from_secs(5), endpoint.wait_for(Option::is_some)).await;
        match found {
            Ok(Ok(found)) => found
                .as_ref()
                .map(|(_, endpoint)| endpoint.clone())
                .ok_or_else(|| "the link has no endpoint".to_owned()),
            _ => Err(lock(&self.bind_error)
                .clone()
                .unwrap_or_else(|| "the link has no endpoint".to_owned())),
        }
    }

    /// The endpoint once it accepts, for a pairing that waits for it.
    pub(crate) async fn accepting_endpoint(&self) -> Result<Endpoint, String> {
        let mut endpoint = self.endpoint.subscribe();
        let found = tokio::time::timeout(
            Duration::from_secs(5),
            endpoint.wait_for(|bound| bound.as_ref().is_some_and(|(bound, _)| bound.accepting)),
        )
        .await;
        match found {
            Ok(Ok(found)) => found
                .as_ref()
                .map(|(_, endpoint)| endpoint.clone())
                .ok_or_else(|| "the link does not accept".to_owned()),
            _ => Err(lock(&self.bind_error)
                .clone()
                .unwrap_or_else(|| "the link does not accept".to_owned())),
        }
    }

    /// Where this computer accepts connections, or would: what it tells
    /// another one it pairs with.
    pub(crate) fn accepting_addresses(&self, endpoint: &Endpoint) -> Vec<SocketAddr> {
        let book = self.book.borrow();
        if !book.bind.is_empty() {
            return book.bind_addresses(book.port);
        }
        let mut addresses: Vec<SocketAddr> = endpoint
            .addr()
            .ip_addrs()
            .filter(|address| !address.ip().is_unspecified())
            .map(|address| SocketAddr::new(address.ip(), book.port))
            .collect();
        addresses.sort();
        addresses.dedup();
        addresses
    }

    async fn accept(self: Arc<Self>, endpoint: Endpoint) {
        while let Some(incoming) = endpoint.accept().await {
            let link = Arc::clone(&self);
            tokio::spawn(async move {
                let connection = match incoming.await {
                    Ok(connection) => connection,
                    Err(error) => {
                        log::debug!("a connection failed: {error}");
                        return;
                    }
                };
                match connection.alpn() {
                    LINK_ALPN | SQUEEZED_LINK_ALPN => link.serve(connection).await,
                    GIT_ALPN => link.serve_git(connection).await,
                    PAIR_ALPN => crate::pairing::asked(link, connection).await,
                    PAGE_ALPN => crate::page::asked(link, connection).await,
                    _ => connection.close(code(close::NOT_PAIRED), b"unknown protocol"),
                }
            });
        }
    }

    /// A paired computer that dialed this one: each of its streams is a
    /// client of the daemon.
    async fn serve(self: Arc<Self>, connection: Connection) {
        let key = connection.remote_id();
        let Some(computer) = self.let_in(&connection) else {
            return;
        };
        log::info!("{} connected", computer.name);
        self.track(&key, Way::In, &connection);
        loop {
            let (send, recv) = match connection.accept_bi().await {
                Ok(streams) => streams,
                Err(error) => {
                    log::info!("{} is gone: {error}", computer.name);
                    break;
                }
            };
            tokio::spawn(bridge::carry_in(
                computer.name.clone(),
                send,
                recv,
                is_squeezed(&connection),
                self.daemon.clone(),
            ));
        }
    }

    /// The computer a connection comes from, if it is let in; else it is
    /// closed. The book is read again for each connection, whatever the
    /// gate let through.
    fn let_in(&self, connection: &Connection) -> Option<Computer> {
        let key = connection.remote_id();
        let Some(computer) = self.book.borrow().computer(&key).cloned() else {
            log::info!("refused a computer that is not paired");
            connection.close(code(close::NOT_PAIRED), b"not paired");
            return None;
        };
        if computer.disconnected {
            log::info!("refused {}, which is disconnected", computer.name);
            connection.close(code(close::DISCONNECTED), b"disconnected");
            return None;
        }
        Some(computer)
    }

    /// A paired computer that fetches from a repository of this one (ADR
    /// 0053).
    async fn serve_git(self: Arc<Self>, connection: Connection) {
        if let Some(computer) = self.let_in(&connection) {
            // Among those that are hung up on with their computer.
            self.track(&connection.remote_id(), Way::Git, &connection);
            crate::git::serve(self, connection, computer.name).await;
        }
    }

    /// Keeps a connection among those the link has, until it ends, and
    /// writes down when the computer was last connected.
    fn track(self: &Arc<Self>, key: &PublicKey, way: Way, connection: &Connection) {
        lock(&self.connections).push(Tracked {
            key: *key,
            way,
            connection: connection.clone(),
        });
        let link = Arc::clone(self);
        let (key, connection) = (*key, connection.clone());
        if way == Way::Git {
            // It is over soon, and nothing is told of it, except to an
            // endpoint that waits for the port to be free.
            tokio::spawn(async move {
                connection.closed().await;
                let id = connection.stable_id();
                drop(connection);
                lock(&link.connections).retain(|tracked| tracked.connection.stable_id() != id);
                if link.endpoint.borrow().is_none() {
                    link.bump();
                }
            });
            return;
        }
        self.bump();
        // The address that worked is kept, first, when this computer dialed:
        // one the other dialed from says nothing of where it accepts.
        let worked = (way == Way::Out)
            .then(|| {
                connection
                    .paths()
                    .iter()
                    .find(|path| path.is_selected())
                    .and_then(|path| match path.remote_addr() {
                        TransportAddr::Ip(address) => Some(*address),
                        _ => None,
                    })
            })
            .flatten();
        tokio::spawn(async move {
            let files = link.files.clone();
            let _ = tokio::task::spawn_blocking(move || {
                files.change(|book| {
                    if let Some(computer) = book.computers.iter_mut().find(|c| c.key == key) {
                        computer.connected = now();
                        if let Some(address) = worked {
                            computer.addresses.retain(|kept| *kept != address);
                            computer.addresses.insert(0, address);
                            computer.addresses.truncate(KEPT_ADDRESSES);
                        }
                    }
                    Ok(())
                })
            })
            .await;
            let reason = connection.closed().await;
            if way == Way::Out
                && let ConnectionError::ApplicationClosed(closed) = &reason
                && [
                    close::NOT_PAIRED,
                    close::FORGOTTEN,
                    close::DISCONNECTED,
                    close::OFFLINE,
                ]
                .map(u64::from)
                .contains(&closed.error_code.into_inner())
            {
                let name = link
                    .book
                    .borrow()
                    .computer(&key)
                    .map(|computer| computer.name.clone())
                    .unwrap_or_default();
                lock(&link.refusals).insert(key, refused(&name, &reason));
            }
            let id = connection.stable_id();
            // Let go of before it is said: the socket is free once no
            // connection holds it.
            drop(connection);
            lock(&link.connections).retain(|tracked| tracked.connection.stable_id() != id);
            link.bump();
        });
    }

    /// Keeps a socket for each computer of the book, and hangs up on those
    /// that are no longer in it.
    async fn keep_sockets(self: Arc<Self>, there: tokio::sync::oneshot::Sender<()>) {
        let mut there = Some(there);
        let mut book = self.book.subscribe();
        let mut listening: HashMap<String, (PublicKey, tokio::task::AbortHandle)> = HashMap::new();
        let directory = self.runtime.computers();
        loop {
            let computers: Vec<(String, PublicKey)> = book
                .borrow_and_update()
                .computers
                .iter()
                .map(|computer| (computer.name.clone(), computer.key))
                .collect();
            listening.retain(|name, (key, task)| {
                let kept = computers.iter().any(|(n, k)| n == name && k == key);
                if !kept {
                    task.abort();
                    let _ = std::fs::remove_dir_all(directory.join(name));
                }
                kept
            });
            for (name, key) in computers {
                if listening.contains_key(&name) {
                    continue;
                }
                match self.listen(&name) {
                    Ok(listener) => {
                        let task = tokio::spawn(Arc::clone(&self).dial_for(key, listener));
                        listening.insert(name, (key, task.abort_handle()));
                    }
                    Err(why) => log::error!("no socket for {name}: {why}"),
                }
            }
            self.hang_up_on_strangers();
            if let Some(there) = there.take() {
                let _ = there.send(());
            }
            if book.changed().await.is_err() {
                return;
            }
        }
    }

    fn listen(&self, name: &str) -> Result<UnixListener, String> {
        let socket = self
            .runtime
            .computer_socket(name)
            .ok_or_else(|| format!("{name:?} cannot name a computer"))?;
        let Some(directory) = socket.parent() else {
            return Err("no directory".to_owned());
        };
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|error| error.to_string())?;
        let _ = std::fs::remove_file(&socket);
        UnixListener::bind(&socket).map_err(|error| format!("{}: {error}", socket.display()))
    }

    /// Hangs up on the computers that are no longer in the book, on those
    /// that are disconnected, and on all of them when this one is offline,
    /// with a code that tells each why.
    fn hang_up_on_strangers(&self) {
        let book = self.book.borrow().clone();
        let mut connections = lock(&self.connections);
        connections.retain(|tracked| {
            let (why, reason): (u32, &[u8]) = match book.computer(&tracked.key) {
                None => {
                    log::info!("hung up on a computer that was forgotten");
                    (close::FORGOTTEN, b"forgotten")
                }
                Some(computer) if computer.disconnected => {
                    log::info!("hung up on {}, which was disconnected", computer.name);
                    (close::DISCONNECTED, b"disconnected")
                }
                Some(_) if book.offline => (close::OFFLINE, b"offline"),
                Some(_) => return true,
            };
            tracked.connection.close(code(why), reason);
            false
        });
        lock(&self.outgoing).retain(|key, _| {
            !book.offline
                && book
                    .computer(key)
                    .is_some_and(|computer| !computer.disconnected)
        });
    }

    /// Carries each client of this computer that connects to the socket
    /// of a computer to that computer.
    async fn dial_for(self: Arc<Self>, key: PublicKey, listener: UnixListener) {
        loop {
            let Ok((local, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(Arc::clone(&self).carry(key, local));
        }
    }

    async fn carry(self: Arc<Self>, key: PublicKey, local: UnixStream) {
        let name = self
            .book
            .borrow()
            .computer(&key)
            .map(|computer| computer.name.clone())
            .unwrap_or_default();
        match self.connection_to(&key).await {
            Ok(connection) => {
                bridge::carry_out(local, connection, |reason| refused(&name, reason)).await;
            }
            Err(why) => bridge::refuse(local, &why).await,
        }
    }

    /// The connection to the computer of `key`, dialed if there is none.
    async fn connection_to(self: &Arc<Self>, key: &PublicKey) -> Result<Connection, String> {
        let slot = Arc::clone(lock(&self.outgoing).entry(*key).or_default());
        let mut held = slot.lock().await;
        if let Some(connection) = held.as_ref().filter(|c| c.close_reason().is_none()) {
            return Ok(connection.clone());
        }
        let connection = self.dial(key, LINK_ALPN).await?;
        self.track(key, Way::Out, &connection);
        *held = Some(connection.clone());
        Ok(connection)
    }

    /// A connection of its own to the computer called `name`, to fetch from
    /// one of its repositories.
    pub(crate) async fn connect_for_git(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<Connection, String> {
        let key = self
            .book
            .borrow()
            .computers
            .iter()
            .find(|computer| computer.name == name)
            .map(|computer| computer.key)
            .ok_or_else(|| format!("no computer called {name} is paired with this one"))?;
        let connection = self.dial(&key, GIT_ALPN).await?;
        self.track(&key, Way::Git, &connection);
        Ok(connection)
    }

    /// Dials the computer of `key`, unless it is not to be reached.
    async fn dial(&self, key: &PublicKey, protocol: &[u8]) -> Result<Connection, String> {
        let computer = self
            .book
            .borrow()
            .computer(key)
            .cloned()
            .ok_or_else(|| "this computer was forgotten".to_owned())?;
        if computer.disconnected {
            return Err(format!(
                "{} is disconnected here: connect it again on the page of the computers, or with \
                 `gypaete computer connect {}`",
                computer.name, computer.name
            ));
        }
        if self.book.borrow().offline {
            return Err(
                "this computer is offline: it reaches the others once it is open or closed again"
                    .to_owned(),
            );
        }
        let endpoint = self.endpoint().await?;
        let target = EndpointAddr::from_parts(
            *key,
            computer
                .addresses
                .iter()
                .chain(lock(&self.nearby).get(key).into_iter().flatten())
                .copied()
                .map(TransportAddr::Ip),
        );
        // An endpoint that closes waits for the connections being made on it,
        // and answers whoever dials this computer that it is refused: none
        // is made any longer than it takes to close it.
        let dialing = endpoint.closed().run_until(async {
            let connecting = endpoint.connect_with_opts(target, protocol, beside(protocol));
            Ok::<_, ConnectError>(connecting.await?.await?)
        });
        let connection = match tokio::time::timeout(DIAL_PATIENCE, dialing).await {
            Ok(Some(Ok(connection))) => connection,
            Ok(None) => {
                return Err(format!(
                    "{} was not reached: this computer closed its connections meanwhile",
                    computer.name
                ));
            }
            Ok(Some(Err(error))) if !is_closing(&error) => {
                log::info!("cannot reach {}: {error}", computer.name);
                return Err(format!("{} cannot be reached: {error}", computer.name));
            }
            // Nobody is there, or will be in a moment.
            Ok(Some(Err(_))) | Err(_) => {
                if let Some(refused) = lock(&self.refusals).get(key) {
                    return Err(format!("{refused}, and it does not answer since"));
                }
                if let Some(port) = crate::nearby::heard_port(self, key) {
                    return Err(format!(
                        "{}. {}",
                        crate::nearby::behind_a_firewall(&computer.name, port),
                        crate::nearby::opening(port)
                    ));
                }
                return Err(format!(
                    "{} does not answer: it may be off, on another network, or not accepting \
                     connections",
                    computer.name
                ));
            }
        };
        log::info!("connected to {}", computer.name);
        lock(&self.refusals).remove(key);
        Ok(connection)
    }

    /// What the link says of itself.
    pub(crate) fn status(&self) -> Value {
        let book = self.book.borrow().clone();
        let bound = self.endpoint.borrow().clone();
        let refusals = lock(&self.refusals).clone();
        let nearby = lock(&self.nearby).clone();
        let pairable: Vec<Value> = {
            let mut pairable: Vec<_> = lock(&self.pairable)
                .iter()
                .filter(|(key, _)| book.computer(key).is_none())
                .map(|(key, near)| {
                    let line = near.line(*key).map(|line| line.to_string());
                    (near.name.clone(), key.to_string(), line)
                })
                .collect();
            pairable.sort();
            pairable
                .into_iter()
                .map(|(name, key, line)| json!({"name": name, "key": key, "line": line}))
                .collect()
        };
        let connections = lock(&self.connections);
        let computers: Vec<Value> = book
            .computers
            .iter()
            .map(|computer| {
                let count = |way| {
                    connections
                        .iter()
                        .filter(|t| t.key == computer.key && t.way == way)
                        .count()
                };
                json!({
                    "name": computer.name,
                    "in": count(Way::In),
                    "out": count(Way::Out),
                    "paired": computer.paired,
                    "connected": computer.connected,
                    "refused": refusals.get(&computer.key),
                    "nearby": nearby.contains_key(&computer.key),
                    "disconnected": computer.disconnected,
                })
            })
            .collect();
        let (accepting, addresses) = match &bound {
            Some((bound, endpoint)) if bound.accepting => (
                true,
                endpoint
                    .bound_sockets()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            ),
            _ => (false, Vec::new()),
        };
        let mut status = json!({
            "accepting": accepting,
            "wants_to_accept": book.accepting,
            "offline": book.offline,
            "port": book.port,
            "addresses": addresses,
            "computers": computers,
            "build": self.build,
            "name": self.host_name,
            "key": self.public().to_string(),
            "pairable": pairable,
            "seen": accepting && book.local_network && self.is_seen(),
            "spent": self.pages.borrow().are_spent(),
            "software": crate::SOFTWARE,
        });
        if let Some(why) = lock(&self.book_error).clone() {
            status["book_error"] = Value::String(why);
        }
        if let Some(why) = lock(&self.bind_error).clone() {
            status["bind_error"] = Value::String(why);
        }
        status
    }
}

/// Has `endpoint` announce `what` on the local network. Nothing is said in
/// the place of what was announced before: the announcement keeps the last
/// value it was given.
fn announce_on(endpoint: &Endpoint, what: Option<&str>) {
    match what.unwrap_or_default().parse() {
        Ok(data) => endpoint.set_user_data_for_address_lookup(Some(data)),
        Err(error) => log::warn!("nothing announced on the local network: {error}"),
    }
}

/// Whether a computer could not be dialed because it is closing: it lets
/// nobody in any more, and has yet to let go of its port.
fn is_closing(error: &ConnectError) -> bool {
    let reason = match error {
        ConnectError::Connection { source, .. }
        | ConnectError::Connecting {
            source: ConnectingError::ConnectionError { source, .. },
            ..
        } => source,
        _ => return false,
    };
    matches!(
        reason,
        ConnectionError::ConnectionClosed(closed)
            if closed.error_code == TransportErrorCode::CONNECTION_REFUSED
    )
}

/// Why a connection to `name` was closed, in words for the user.
pub(crate) fn refused(name: &str, reason: &ConnectionError) -> String {
    match reason {
        ConnectionError::ApplicationClosed(closed) => {
            match u32::try_from(closed.error_code.into_inner()).unwrap_or(0) {
                close::NOT_PAIRED => format!(
                    "{name} does not know this computer: it was forgotten there, or never \
                     paired. `gypaete computer forget {name}` forgets it here too, and they can \
                     be paired again"
                ),
                close::FORGOTTEN => format!("{name} forgot this computer"),
                close::DISCONNECTED => format!("{name} disconnected this computer"),
                close::OFFLINE => format!("{name} is offline"),
                close::STOPPING => format!("the link of {name} stopped"),
                close::NOT_PAIRING => format!("{name} does not wait to be paired"),
                close::NOT_SHOWN => {
                    format!("{name} takes no request now: open its page \"Computers\" again")
                }
                _ => format!("{name} closed the connection"),
            }
        }
        ConnectionError::TimedOut => format!("{name} no longer answers"),
        ConnectionError::LocallyClosed => "the link closed the connection".to_owned(),
        other => format!("the connection to {name} was lost: {other}"),
    }
}

/// What is offered beside a protocol to the computer that is dialed, which
/// chooses.
fn beside(protocol: &[u8]) -> ConnectOptions {
    let offered = if protocol == LINK_ALPN {
        vec![SQUEEZED_LINK_ALPN.to_vec()]
    } else {
        Vec::new()
    };
    ConnectOptions::new().with_additional_alpns(offered)
}

/// Whether the computers at both ends of a connection compress what they
/// send of the client protocol.
pub(crate) fn is_squeezed(connection: &Connection) -> bool {
    connection.alpn() == SQUEEZED_LINK_ALPN
}

/// Lets in, after the handshake, only the computers of the book, and those
/// that come to be paired while it is asked for. Nothing of theirs reaches
/// the link before.
#[derive(Debug)]
struct Gate {
    book: watch::Receiver<Book>,
    pairing: watch::Receiver<bool>,
    pages: watch::Receiver<Pages>,
}

impl EndpointHooks for Gate {
    async fn after_handshake<'a>(&'a self, connection: &'a Connection) -> AfterHandshakeOutcome {
        if connection.side() == Side::Client {
            // Dialed by this computer, to a key it chose.
            return AfterHandshakeOutcome::accept();
        }
        let disconnected = matches!(connection.alpn(), LINK_ALPN | SQUEEZED_LINK_ALPN | GIT_ALPN)
            && self
                .book
                .borrow()
                .computer(&connection.remote_id())
                .is_some_and(|computer| computer.disconnected);
        let allowed = match connection.alpn() {
            LINK_ALPN | SQUEEZED_LINK_ALPN | GIT_ALPN => {
                !disconnected
                    && self
                        .book
                        .borrow()
                        .computer(&connection.remote_id())
                        .is_some()
            }
            PAIR_ALPN => *self.pairing.borrow(),
            PAGE_ALPN => {
                self.book.borrow().accepting && self.pages.borrow().hear(&connection.remote_id())
            }
            _ => false,
        };
        if allowed {
            AfterHandshakeOutcome::accept()
        } else {
            // Its key is not written: a log is no place for one.
            let (why, reason): (u32, &[u8]) = if disconnected {
                log::info!("refused a computer that is disconnected");
                (close::DISCONNECTED, b"disconnected")
            } else if connection.alpn() == PAIR_ALPN {
                log::info!("refused a computer that came to pair: this one is not pairing");
                (close::NOT_PAIRING, b"not pairing")
            } else if connection.alpn() == PAGE_ALPN {
                log::info!("refused a computer that asked to pair: no page takes it");
                (close::NOT_SHOWN, b"not shown")
            } else {
                log::info!("refused a computer it does not know");
                (close::NOT_PAIRED, b"not paired")
            };
            AfterHandshakeOutcome::Reject {
                error_code: code(why),
                reason: reason.to_vec(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn endpoint(answers: &[&[u8]]) -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .expect("an address")
            .alpns(answers.iter().map(|alpn| alpn.to_vec()).collect())
            .bind()
            .await
            .expect("an endpoint")
    }

    /// Whether both ends compress, once one that answers to `answers` was
    /// dialed with `options`.
    async fn squeezed(answers: &[&[u8]], options: ConnectOptions) -> (bool, bool) {
        let (here, there) = (endpoint(&[]).await, endpoint(answers).await);
        let address = EndpointAddr::from_parts(
            there.id(),
            there.bound_sockets().into_iter().map(TransportAddr::Ip),
        );
        let answering = tokio::spawn({
            let there = there.clone();
            async move {
                let incoming = there.accept().await.expect("somebody dials");
                let connection = incoming.await.expect("they connect");
                let squeezed = is_squeezed(&connection);
                connection.closed().await;
                squeezed
            }
        });
        let connecting = here
            .connect_with_opts(address, LINK_ALPN, options)
            .await
            .expect("an address to dial");
        let connection = connecting.await.expect("connected");
        let dialed = is_squeezed(&connection);
        connection.close(code(0), b"done");
        let answered = answering.await.expect("it answered");
        here.close().await;
        there.close().await;
        (dialed, answered)
    }

    #[tokio::test]
    async fn two_computers_compress_when_both_know_how() {
        assert_eq!(squeezed(&ANSWERED, beside(LINK_ALPN)).await, (true, true));
        // One of them is of a build before this one: the computer that is
        // dialed, then the one that dials.
        let before = [LINK_ALPN, GIT_ALPN, PAIR_ALPN, PAGE_ALPN];
        assert_eq!(squeezed(&before, beside(LINK_ALPN)).await, (false, false));
        assert_eq!(
            squeezed(&ANSWERED, ConnectOptions::new()).await,
            (false, false)
        );
    }
}
