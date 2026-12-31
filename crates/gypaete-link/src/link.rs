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
    AfterHandshakeOutcome, Connection, ConnectionError, EndpointHooks, Side, VarInt, presets,
};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey, TransportAddr};
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

use crate::book::{Book, Files, now};
use crate::bridge::{self, Daemon};
use crate::code::Line;
use crate::pairing::Window;

/// The protocol of two links: the client protocol, carried.
pub(crate) const LINK_ALPN: &[u8] = b"gypaete/link/1";
/// The protocol of two links that are being paired.
pub(crate) const PAIR_ALPN: &[u8] = b"gypaete/pair/1";

/// How long a computer is given to answer when it is dialed.
const DIAL_PATIENCE: Duration = Duration::from_secs(10);

/// How many addresses are kept of each computer, the last that worked first.
const KEPT_ADDRESSES: usize = 4;

/// How long is waited before each new try at a port that is held, in
/// milliseconds: a link that was just replaced lets go of it within
/// moments. After the last one, about fifty seconds in all, it is tried
/// again only when something changes or the user asks.
const PORT_WAITS: [u64; 10] = [50, 100, 200, 400, 800, 1_600, 3_200, 6_400, 12_800, 25_600];

/// How many of these waits pass before this computer reaches the others
/// from another port. Those who dial wait for the port meanwhile, and are
/// not hung up on when it comes.
const PORT_WAITS_BEFORE_DIALING: usize = 4;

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
}

struct Tracked {
    key: PublicKey,
    way: Way,
    connection: Connection,
}

/// A connection to a computer, for a client of this one.
struct Reached {
    connection: Connection,
    /// It was there already, and may have been closed at the other end a
    /// moment ago.
    kept: bool,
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

impl Bound {
    fn port(&self) -> u16 {
        self.addresses.first().map_or(0, SocketAddr::port)
    }

    /// Whether its port can be bound now: tried, and let go of.
    fn is_free(&self) -> bool {
        self.addresses
            .iter()
            .all(|address| match std::net::UdpSocket::bind(address) {
                Ok(_) => true,
                // Any other fault is for the endpoint to say.
                Err(error) => error.kind() != std::io::ErrorKind::AddrInUse,
            })
    }
}

/// A port that could not be bound, while it is tried again.
struct Held {
    wanted: Bound,
    /// Why it could not.
    why: String,
    /// How many of [`PORT_WAITS`] passed.
    waits: usize,
    /// When it is tried again; `None` once there was enough of it.
    next: Option<Instant>,
}

impl Held {
    fn new(wanted: Bound, why: String) -> Self {
        let mut held = Self {
            wanted,
            why,
            waits: 0,
            next: None,
        };
        held.wait();
        held
    }

    /// Waits once more, if any wait is left.
    fn wait(&mut self) {
        self.next = PORT_WAITS
            .get(self.waits)
            .map(|wait| Instant::now() + Duration::from_millis(*wait));
        self.waits += 1;
    }

    /// Why nobody comes in meanwhile, and what is done about it.
    fn in_words(&self) -> String {
        let why = &self.why;
        if self.next.is_some() {
            format!("{why}; it is tried again for a minute")
        } else {
            format!("{why}; `gypaete computer accept on` tries again")
        }
    }

    /// Whether this computer now reaches the others from another port.
    fn dials_meanwhile(&self) -> bool {
        self.waits > PORT_WAITS_BEFORE_DIALING
    }
}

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
    endpoint: watch::Sender<Option<(Bound, Endpoint)>>,
    /// Why the port could not be bound, when it could not.
    bind_error: Mutex<Option<String>>,
    /// Told when the user asks for a port that is held to be tried again.
    pub(crate) port_asked: Notify,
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
    /// The computers heard on the local network that wait to be paired,
    /// with the name they offer and the line they show (ADR 0062).
    pub(crate) pairable: Mutex<HashMap<PublicKey, (String, Line)>>,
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
    /// The computers whose socket is there, for the programs of this one.
    reachable: watch::Sender<Vec<String>>,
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
            endpoint: watch::Sender::new(None),
            bind_error: Mutex::new(None),
            port_asked: Notify::new(),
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
            reachable: watch::Sender::new(Vec::new()),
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
        let accepting =
            (book.accepting && !book.computers.is_empty()) || *self.pairing_open.borrow();
        let port = if accepting { book.port } else { 0 };
        Some(Bound {
            accepting,
            local_network: book.local_network,
            addresses: book.bind_addresses(port),
        })
    }

    /// Keeps the endpoint bound as the book and the pairing want it.
    async fn keep_endpoint(self: Arc<Self>) {
        let mut book = self.book.subscribe();
        let mut open = self.pairing_open.subscribe();
        let mut busy = self.pairing_busy.subscribe();
        let mut stopping = self.stopping.subscribe();
        // The port, while another program has it.
        let mut held: Option<Held> = None;
        loop {
            let wanted = self.wanted();
            if held.as_ref().map(|held| &held.wanted) != wanted.as_ref() {
                held = None;
            }
            let current = self
                .endpoint
                .borrow()
                .as_ref()
                .map(|(bound, _)| bound.clone());
            let is_busy = *busy.borrow_and_update();
            let keeps = match &held {
                _ if current == wanted => {
                    self.port_is(None);
                    true
                }
                // The one that dials meanwhile stays, with its connections,
                // until the port is free.
                Some(held) => current.is_some() && !held.wanted.is_free(),
                None => false,
            };
            if !keeps && !(is_busy && current.is_some()) {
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
                        self.port_is(None);
                        None
                    }
                    Some(wanted) => match self.bind(&wanted).await {
                        Ok(endpoint) => {
                            held = None;
                            self.port_is(None);
                            Some((wanted, endpoint))
                        }
                        Err(why) => {
                            let held = held.get_or_insert_with(|| {
                                log::warn!("{why}; it is tried again");
                                Held::new(wanted.clone(), why)
                            });
                            if held.dials_meanwhile() {
                                self.bind_to_dial(&wanted).await
                            } else {
                                None
                            }
                        }
                    },
                };
                self.start(endpoint);
            }
            if let Some(held) = &held {
                self.port_is(Some(held.in_words()));
            }
            let next = held.as_ref().and_then(|held| held.next);
            let again = async {
                match next {
                    Some(next) => tokio::time::sleep_until(next).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = book.changed() => {}
                _ = open.changed() => {}
                _ = busy.changed() => {}
                () = self.port_asked.notified() => if let Some(held) = &mut held {
                    held.waits = 0;
                    held.wait();
                },
                () = again => if let Some(held) = &mut held {
                    held.wait();
                    if held.next.is_none() {
                        log::error!("{}: it is tried for the last time", held.why);
                    }
                },
                _ = stopping.wait_for(|stop| *stop) => return,
            }
        }
    }

    /// Says why the port could not be bound, or that it was.
    fn port_is(&self, why: Option<String>) {
        let mut said = lock(&self.bind_error);
        if *said != why {
            *said = why;
            drop(said);
            self.bump();
        }
    }

    /// An endpoint on a port the system chooses, from which this computer
    /// still reaches the others while the one it accepts on is held.
    async fn bind_to_dial(&self, wanted: &Bound) -> Option<(Bound, Endpoint)> {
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

    /// Uses `endpoint`, just bound: accepts on it, listens on the local
    /// network, and gives it to those who dial.
    fn start(self: &Arc<Self>, endpoint: Option<(Bound, Endpoint)>) {
        if let Some((bound, endpoint)) = &endpoint {
            if bound.accepting {
                log::info!("accepting on {:?}", endpoint.bound_sockets());
                tokio::spawn(Arc::clone(self).accept(endpoint.clone()));
            }
            if bound.local_network {
                match crate::nearby::listen(self, endpoint, bound.accepting) {
                    Ok(task) => *lock(&self.listening) = Some(task),
                    Err(why) => log::warn!("{why}"),
                }
            }
            if let Some(what) = lock(&self.announcing).as_deref() {
                announce_on(endpoint, Some(what));
            }
        }
        self.endpoint.send_replace(endpoint);
        self.bump();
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
        if what.is_none() && lock(&self.announcing).is_none() {
            return;
        }
        let endpoint = self
            .endpoint
            .borrow()
            .as_ref()
            .map(|(_, endpoint)| endpoint.clone());
        if let Some(endpoint) = endpoint {
            announce_on(&endpoint, what.as_deref());
        }
        *lock(&self.announcing) = what;
    }

    async fn bind(&self, bound: &Bound) -> Result<Endpoint, String> {
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(self.secret.clone())
            .clear_ip_transports()
            .hooks(Gate {
                book: self.book.subscribe(),
                pairing: self.pairing_open.subscribe(),
            });
        for address in &bound.addresses {
            builder = builder
                .bind_addr(*address)
                .map_err(|error| format!("cannot bind {address}: {error}"))?;
        }
        if bound.accepting {
            builder = builder.alpns(vec![LINK_ALPN.to_vec(), PAIR_ALPN.to_vec()]);
        }
        builder
            .bind()
            .await
            .map_err(|error| format!("cannot bind the port {}: {error}", bound.port()))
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
                    LINK_ALPN => link.serve(connection).await,
                    PAIR_ALPN => crate::pairing::asked(link, connection).await,
                    _ => connection.close(code(close::NOT_PAIRED), b"unknown protocol"),
                }
            });
        }
    }

    /// A paired computer that dialed this one: each of its streams is a
    /// client of the daemon.
    async fn serve(self: Arc<Self>, connection: Connection) {
        let key = connection.remote_id();
        // Read again for each connection, whatever the gate let through.
        let Some(computer) = self.book.borrow().computer(&key).cloned() else {
            log::info!("refused a computer that is not paired");
            connection.close(code(close::NOT_PAIRED), b"not paired");
            return;
        };
        if computer.disconnected {
            log::info!("refused {}, which is disconnected", computer.name);
            connection.close(code(close::DISCONNECTED), b"disconnected");
            return;
        }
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
                self.daemon.clone(),
            ));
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
        self.bump();
        let link = Arc::clone(self);
        let (key, connection) = (*key, connection.clone());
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
            if way == Way::Out && is_refusal(&reason) {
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
            self.reachable
                .send_replace(listening.keys().cloned().collect());
            if let Some(there) = there.take() {
                let _ = there.send(());
            }
            if book.changed().await.is_err() {
                return;
            }
        }
    }

    /// Waits for the socket of a computer that was just put in the book, so
    /// that who is told of it can connect to it at once. Not for long: one
    /// that cannot be made is said in the log, and the pairing holds.
    pub(crate) async fn wait_until_reachable(&self, name: &str) {
        let mut reachable = self.reachable.subscribe();
        let there = reachable.wait_for(|names| names.iter().any(|n| n == name));
        let _ = tokio::time::timeout(Duration::from_secs(5), there).await;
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
        let (mut read, write) = local.into_split();
        let Ok(hello) = bridge::hello(&mut read).await else {
            return;
        };
        let mut dialed_again = false;
        let why = loop {
            let connection = match self.connection_to(&key).await {
                Ok(connection) => connection,
                Err(why) => break why,
            };
            match bridge::open(&hello, &connection.connection).await {
                Ok(opened) => {
                    return bridge::carry_out((read, write), opened, &connection.connection).await;
                }
                // The other end closed it, and it was not known here yet:
                // it is dialed as if there had been none.
                Err(bridge::NotOpened::Closed(reason))
                    if connection.kept && !dialed_again && !is_refusal(&reason) =>
                {
                    dialed_again = true;
                }
                Err(bridge::NotOpened::Closed(reason)) => break refused(&name, &reason),
                Err(bridge::NotOpened::HungUp(why)) => break why,
            }
        };
        bridge::refuse(write, &why).await;
    }

    /// The connection to the computer of `key`, dialed if there is none.
    async fn connection_to(self: &Arc<Self>, key: &PublicKey) -> Result<Reached, String> {
        let slot = Arc::clone(lock(&self.outgoing).entry(*key).or_default());
        let mut held = slot.lock().await;
        if let Some(connection) = held.as_ref().filter(|c| c.close_reason().is_none()) {
            return Ok(Reached {
                connection: connection.clone(),
                kept: true,
            });
        }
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
        let connection =
            match tokio::time::timeout(DIAL_PATIENCE, endpoint.connect(target, LINK_ALPN)).await {
                Ok(Ok(connection)) => connection,
                Ok(Err(error)) => {
                    log::info!("cannot reach {}: {error}", computer.name);
                    return Err(format!("{} cannot be reached: {error}", computer.name));
                }
                Err(_) => {
                    if let Some(refused) = lock(&self.refusals).get(key) {
                        return Err(format!("{refused}, and it does not answer since"));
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
        self.track(key, Way::Out, &connection);
        *held = Some(connection.clone());
        Ok(Reached {
            connection,
            kept: false,
        })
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
                .map(|(_, (name, line))| (name.clone(), line.to_string()))
                .collect();
            pairable.sort();
            pairable
                .into_iter()
                .map(|(name, line)| json!({"name": name, "line": line}))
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
            "pairable": pairable,
            "software": crate::SOFTWARE.as_str(),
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

/// Whether the other end closed a connection because it lets this computer
/// in no more: dialing it again changes nothing.
fn is_refusal(reason: &ConnectionError) -> bool {
    matches!(reason, ConnectionError::ApplicationClosed(closed)
        if [
            close::NOT_PAIRED,
            close::FORGOTTEN,
            close::DISCONNECTED,
            close::OFFLINE,
        ]
        .map(u64::from)
        .contains(&closed.error_code.into_inner()))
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
                _ => format!("{name} closed the connection"),
            }
        }
        ConnectionError::TimedOut => format!("{name} no longer answers"),
        ConnectionError::LocallyClosed => "the link closed the connection".to_owned(),
        other => format!("the connection to {name} was lost: {other}"),
    }
}

/// Lets in, after the handshake, only the computers of the book, and those
/// that come to be paired while it is asked for. Nothing of theirs reaches
/// the link before.
#[derive(Debug)]
struct Gate {
    book: watch::Receiver<Book>,
    pairing: watch::Receiver<bool>,
}

impl EndpointHooks for Gate {
    async fn after_handshake<'a>(&'a self, connection: &'a Connection) -> AfterHandshakeOutcome {
        if connection.side() == Side::Client {
            // Dialed by this computer, to a key it chose.
            return AfterHandshakeOutcome::accept();
        }
        let disconnected = connection.alpn() == LINK_ALPN
            && self
                .book
                .borrow()
                .computer(&connection.remote_id())
                .is_some_and(|computer| computer.disconnected);
        let allowed = match connection.alpn() {
            LINK_ALPN => {
                !disconnected
                    && self
                        .book
                        .borrow()
                        .computer(&connection.remote_id())
                        .is_some()
            }
            PAIR_ALPN => *self.pairing.borrow(),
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
