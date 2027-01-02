//! The link that runs (ADR 0050): one iroh endpoint, which lets the paired
//! computers in and joins their streams to the daemon of this computer, and
//! dials them for the clients of this computer, each of which has a socket
//! in the runtime directory that looks like the one of a daemon.
//!
//! The book of the paired computers is read again whenever it changes on
//! disk, and the link does at once what it says: a computer that is
//! forgotten is hung up on, and one that is paired gets its socket.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gypaete_proto::handshake::waits_for_daemon;
use gypaete_proto::local::RuntimeDir;
use iroh::address_lookup::AddrFilter;
use iroh::endpoint::{
    AfterHandshakeOutcome, ConnectError, ConnectOptions, ConnectingError, Connection,
    ConnectionError, EndpointHooks, IncomingAddr, Side, TransportErrorCode, VarInt, presets,
};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey, TransportAddr};
use n0_future::StreamExt as _;
use serde_json::{Value, json};
use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;

use crate::book::{Book, Computer, Files, now};
use crate::bridge::{self, Daemon};
use crate::git::GIT_ALPN;
use crate::nearby::Near;
use crate::page::Pages;
use crate::pairing::{Peer, Window};
use crate::{lines, relay};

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

/// How long a computer that can be reached through a relay is first looked
/// for without one, and then at the relay where it was last, before the
/// other relays of its list are asked.
const DIRECT_FIRST: Duration = Duration::from_secs(1);
const LAST_RELAY_FIRST: Duration = Duration::from_secs(2);

/// How long an endpoint that is closing is given before the one that takes
/// its place is dialed.
const CLOSING_WAIT: Duration = Duration::from_millis(100);

/// How long a connection that was made to tell another computer where this
/// one is stays, for a client to use it.
const TELLING: Duration = Duration::from_secs(10);

/// How long the code for a phone waits for this computer to be at a relay.
const RELAY_FOR_A_CODE: Duration = Duration::from_secs(5);

/// How long passes, at least, before what a computer says of where it is,
/// or that it connected again, is written once more: it can say it as often
/// as it likes, and each time the book is written and read again.
const WRITTEN_APART: Duration = Duration::from_secs(10);

/// How long passes, at least, between two lines of the log that say that
/// computers were refused for the same reason.
const REFUSALS_APART: Duration = Duration::from_secs(60);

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
    /// It told where it is, and no client came to use the connection.
    pub(crate) const TOLD: u32 = 8;
    /// The relay it went through is lost.
    pub(crate) const LOST: u32 = 9;
    /// No page "Computers" takes the request here (ADR 0067).
    pub(crate) const NOT_SHOWN: u32 = 10;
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

/// A connection to a computer, for a client of this one.
struct Reached {
    connection: Connection,
    /// It was there already, and may have been closed at the other end a
    /// moment ago.
    kept: bool,
}

/// The connection to a computer that was dialed.
struct Dialed {
    connection: Connection,
    /// A client used it: it is kept until it is lost.
    used: bool,
}

/// The last word of a computer on where it is, until it is written down, and
/// when the next one may be.
type Said = (Instant, Option<Vec<RelayUrl>>);

/// What came of dialing a computer, for all those who reach it.
#[derive(Default)]
struct Slot {
    dialed: Option<Dialed>,
    /// When it was last dialed in vain, and why. Whoever waited meanwhile
    /// is told the same, and does not dial it once more.
    failed: Option<(Instant, String)>,
}

/// Says in the log that computers were refused, without a line for each: a
/// stranger can come back as often as it likes.
#[derive(Debug, Default)]
struct Refusals(Mutex<HashMap<&'static str, (Instant, u32)>>);

impl Refusals {
    fn say(&self, what: &'static str) {
        if let Some(line) = self.line(what) {
            log::info!("{line}");
        }
    }

    /// What is to be written, if anything is now.
    fn line(&self, what: &'static str) -> Option<String> {
        let now = Instant::now();
        let mut said = lock(&self.0);
        match said.get_mut(what) {
            Some((last, more)) if last.elapsed() < REFUSALS_APART => {
                *more += 1;
                None
            }
            before => {
                let more = before.map_or(0, |(_, more)| *more);
                said.insert(what, (now, 0));
                Some(if more == 0 {
                    what.to_owned()
                } else {
                    format!("{what}; and {more} times more since it was last said")
                })
            }
        }
    }
}

/// What the endpoint is bound as.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bound {
    /// Whether it lets other computers in.
    accepting: bool,
    /// Whether it listens on the local network, and announces itself
    /// there when it accepts.
    local_network: bool,
    /// Whether it uses relays (ADR 0068). One that does not has nothing in
    /// it that could contact any.
    relays: bool,
    addresses: Vec<SocketAddr>,
}

/// The computer that is asked to pair, and what takes its request in.
type Asking = (PublicKey, mpsc::Sender<(Peer, Value)>);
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

/// What a link runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Computer,
    /// It reaches computers, and lets nobody in (ADR 0070).
    Phone,
}

pub(crate) struct Link {
    pub(crate) kind: Kind,
    /// Whether the application of the phone is out of sight: no connection
    /// is kept, and nothing goes on the network.
    resting: watch::Sender<bool>,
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
    /// Told when the user asks for a port that is held to be tried again.
    pub(crate) port_asked: Notify,
    /// The connection to each computer that was dialed, shared by the
    /// clients of this computer that reach it.
    outgoing: Mutex<HashMap<PublicKey, Arc<tokio::sync::Mutex<Slot>>>>,
    connections: Mutex<Vec<Tracked>>,
    /// What each computer said of where it is.
    said: Mutex<HashMap<PublicKey, Said>>,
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
    /// The computers whose socket is there, for the programs of this one.
    reachable: watch::Sender<Vec<String>>,
    stopping: watch::Sender<bool>,
    /// The relay this computer is at, when it is at one.
    relay: watch::Sender<Option<RelayUrl>>,
    /// Where the paired computers can find this one, which they are told:
    /// the relay it is at, then the others of its list. The number changes
    /// when those that are not connected are to be told as well.
    whereabouts: watch::Sender<(u64, Vec<RelayUrl>)>,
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
        kind: Kind,
    ) -> Arc<Self> {
        let link = Arc::new(Self {
            kind,
            resting: watch::Sender::new(false),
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
            port_asked: Notify::new(),
            outgoing: Mutex::new(HashMap::new()),
            connections: Mutex::new(Vec::new()),
            said: Mutex::new(HashMap::new()),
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
            relay: watch::Sender::new(None),
            whereabouts: watch::Sender::new((0, Vec::new())),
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
            self.find_whereabouts(false);
            self.bump();
        }
    }

    /// The relay this computer is at now, or none.
    pub(crate) fn relay_is(&self, relay: Option<RelayUrl>) {
        let came = relay.is_some();
        self.relay.send_replace(relay);
        self.find_whereabouts(came);
        self.bump();
    }

    /// This computer lost the relay `lost`. The connections that go through
    /// it are over: iroh would keep them half a minute, and send what dials
    /// the same computers the same way meanwhile.
    pub(crate) fn lost_relay(&self, lost: &RelayUrl) {
        self.relay_is(None);
        for tracked in lock(&self.connections).iter() {
            let paths = tracked.connection.paths();
            let is_lost = paths.iter().any(|path| {
                path.is_selected()
                    && matches!(path.remote_addr(), TransportAddr::Relay(relay) if relay == lost)
            });
            if is_lost {
                tracked
                    .connection
                    .close(code(close::LOST), b"lost the relay");
            }
        }
    }

    /// Whether this is the link of a phone.
    pub(crate) fn is_phone(&self) -> bool {
        self.kind == Kind::Phone
    }

    /// Lets go of the network, or takes it again: for a phone whose
    /// application is out of sight, and comes back.
    pub(crate) fn rest(&self, rests: bool) {
        self.resting.send_if_modified(|resting| {
            let changed = *resting != rests;
            *resting = rests;
            changed
        });
    }

    /// The system says that the network is another one, where iroh cannot
    /// see it by itself.
    pub(crate) async fn network_changed(&self) {
        let endpoint = self
            .endpoint
            .borrow()
            .as_ref()
            .map(|(_, endpoint)| endpoint.clone());
        if let Some(endpoint) = endpoint {
            endpoint.network_change().await;
        }
    }

    /// Finds where the paired computers can find this one, and has them told
    /// if it changed: those that are connected, and the others as well when
    /// the list did, or when this computer `came` to a relay, for they may
    /// have lost it meanwhile.
    ///
    /// A computer that lets nobody in for now says nothing of it: the others
    /// would no longer know where to find it afterwards.
    fn find_whereabouts(&self, came: bool) {
        let list = {
            let book = self.book.borrow();
            // Nobody has to find a phone.
            if book.anywhere == Some(true) && !self.is_phone() {
                book.relays()
            } else {
                Vec::new()
            }
        };
        let mut relays = list.clone();
        if let Some(at) = self.relay.borrow().as_ref()
            && let Some(position) = relays.iter().position(|relay| relay == at)
        {
            let at = relays.remove(position);
            relays.insert(0, at);
        }
        self.whereabouts.send_if_modified(|(number, known)| {
            let other_list =
                known.len() != relays.len() || known.iter().any(|relay| !relays.contains(relay));
            if *known == relays && !came {
                return false;
            }
            if other_list || came {
                *number += 1;
            }
            *known = relays;
            true
        });
    }

    /// Where the paired computers can find this one.
    pub(crate) fn whereabouts(&self) -> Vec<String> {
        let whereabouts = self.whereabouts.borrow();
        whereabouts.1.iter().map(ToString::to_string).collect()
    }

    /// The same, for the code a phone reads: waited for when this computer
    /// uses relays, for it may just have started to. None when none answers
    /// soon: the phone is then paired on the network of this computer.
    pub(crate) async fn relay_to_be_found_at(&self) -> Option<RelayUrl> {
        if !matches!(&*self.endpoint.borrow(), Some((bound, _)) if bound.relays) {
            return None;
        }
        let mut relay = self.relay.subscribe();
        let there = tokio::time::timeout(RELAY_FOR_A_CODE, relay.wait_for(Option::is_some));
        there.await.ok()?.ok()?.clone()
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
        tokio::spawn(Arc::clone(&self).keep_telling());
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
        if book.offline || *self.resting.borrow() {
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
            relays: match self.kind {
                Kind::Computer => {
                    book.uses_relays() || (self.waits_for_a_phone() && book.would_use_relays())
                }
                Kind::Phone => book.reaches_through_relays(),
            },
            addresses: book.bind_addresses(port),
        })
    }

    /// Keeps the endpoint bound as the book and the pairing want it.
    async fn keep_endpoint(self: Arc<Self>) {
        let mut book = self.book.subscribe();
        let mut open = self.pairing_open.subscribe();
        let mut busy = self.pairing_busy.subscribe();
        let mut pages = self.pages.subscribe();
        let mut resting = self.resting.subscribe();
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
                let connected: BTreeSet<PublicKey> = lock(&self.connections)
                    .iter()
                    .filter(|tracked| tracked.way != Way::Git)
                    .map(|tracked| tracked.key)
                    .collect();
                if let Some((_, old)) = self.endpoint.send_replace(None) {
                    self.relay_is(None);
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
                        log::info!("nothing goes on the network for now");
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
                // Those that were connected are again, for their clients.
                for key in connected {
                    tokio::spawn(Arc::clone(&self).tell(key));
                }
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
                _ = pages.changed() => {}
                _ = resting.changed() => {}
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
            relays: wanted.relays,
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
            if bound.relays {
                tokio::spawn(relay::keep(Arc::clone(self), endpoint.clone()));
            }
        }
        self.endpoint.send_replace(endpoint);
        if self.announcement().is_some() {
            self.announce_again();
        }
        self.bump();
    }

    /// Once the endpoint is closed: drops the connections kept to be used
    /// again, and waits for those that are followed to be let go of, which
    /// their closing tells at once. A bridged stream may hold one a little
    /// longer: the wait has an end.
    async fn let_go_of_connections(&self) {
        for slot in lock(&self.outgoing).values() {
            if let Ok(mut held) = slot.try_lock() {
                held.dialed = None;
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
            .dns_resolver(if self.is_phone() {
                relay::names_of_the_system()
            } else {
                relay::names()
            })
            .hooks(Gate {
                book: self.book.subscribe(),
                pairing: self.pairing_open.subscribe(),
                pages: self.pages.subscribe(),
                refusals: Refusals::default(),
            });
        if bound.relays {
            builder = builder
                .relay_mode(relay::mode())
                .net_report_config(relay::reports())
                // What a relay tells of this computer is not for everyone on
                // the local network.
                .addr_filter(AddrFilter::new(|addresses| {
                    let here = addresses.iter().filter(
                        |address| matches!(address, TransportAddr::Ip(ip) if is_of_here(ip)),
                    );
                    Cow::Owned(here.cloned().collect())
                }));
        }
        for address in &bound.addresses {
            builder = builder
                .bind_addr(*address)
                .map_err(|error| format!("cannot bind {address}: {error}"))?;
        }
        if bound.accepting {
            builder = builder.alpns(ANSWERED.map(<[u8]>::to_vec).to_vec());
        }
        builder
            .bind()
            .await
            .map_err(|error| format!("cannot bind the port {}: {error}", bound.port()))
    }

    /// The endpoint, once there is one.
    pub(crate) async fn endpoint(&self) -> Result<Endpoint, String> {
        self.next_endpoint(&mut self.endpoint.subscribe()).await
    }

    /// The endpoint, once there is one: `endpoint` then tells when another
    /// takes its place.
    async fn next_endpoint(
        &self,
        endpoint: &mut watch::Receiver<Option<(Bound, Endpoint)>>,
    ) -> Result<Endpoint, String> {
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

    /// The endpoint to reach the computer of a line from: one that uses
    /// relays when the line names some. A phone that was never paired has
    /// none that does, and no reason to keep one: it gets one for this.
    pub(crate) async fn endpoint_to_pair(&self, needs_relays: bool) -> Result<Endpoint, String> {
        let uses_relays = matches!(&*self.endpoint.borrow(), Some((bound, _)) if bound.relays);
        if !needs_relays || uses_relays || !self.is_phone() {
            return self.endpoint().await;
        }
        let addresses = self.book.borrow().bind_addresses(0);
        self.bind(&Bound {
            accepting: false,
            local_network: false,
            relays: true,
            addresses,
        })
        .await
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
            .filter(|address| !address.ip().is_unspecified() && is_of_here(address))
            .map(|address| SocketAddr::new(address.ip(), book.port))
            .collect();
        addresses.sort();
        addresses.dedup();
        addresses
    }

    async fn accept(self: Arc<Self>, endpoint: Endpoint) {
        let refusals = Refusals::default();
        while let Some(incoming) = endpoint.accept().await {
            // A relay names the key of who comes, before the handshake, in
            // which iroh could tell the addresses of this computer. One that
            // is not paired is sent nothing at all: `refuse` would answer.
            // One that is paired meanwhile is heard at its next packet.
            let relayed = match incoming.remote_addr() {
                IncomingAddr::Relay { endpoint_id, .. } => Some(endpoint_id),
                _ => None,
            };
            // While a phone is waited for, one that is not paired is heard:
            // it may be on another network, and only who has the secret of
            // the code goes further (ADR 0070).
            if let Some(key) = relayed
                && self.book.borrow().computer(&key).is_none()
                && !self.waits_for_a_phone()
            {
                incoming.ignore();
                refusals.say("gave no answer to a computer it does not know, through a relay");
                continue;
            }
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
                    // The relay named another key than the one it has: it
                    // could only end a pairing that waits.
                    PAIR_ALPN if relayed.is_some_and(|key| key != connection.remote_id()) => {
                        connection.close(code(close::NOT_PAIRING), b"not the key of the relay");
                    }
                    // The page is seen on the local network, and asked from
                    // there alone (ADR 0067).
                    PAGE_ALPN if relayed.is_some() => {
                        connection.close(code(close::NOT_SHOWN), b"not shown to a relay");
                    }
                    PAIR_ALPN => {
                        crate::pairing::asked(link, connection, relayed.is_some()).await;
                    }
                    PAGE_ALPN => crate::page::asked(link, connection).await,
                    _ => connection.close(code(close::NOT_PAIRED), b"unknown protocol"),
                }
            });
        }
    }

    /// Whether a code is shown here for a phone to read.
    fn waits_for_a_phone(&self) -> bool {
        lock(&self.window)
            .as_ref()
            .is_some_and(Window::is_for_phone)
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
        // It may have been forgotten meanwhile.
        self.hang_up_on_strangers();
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
            self.hang_up_on_strangers();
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
        let worked = (way == Way::Out).then(|| address_of(&connection)).flatten();
        tokio::spawn(async move {
            let files = link.files.clone();
            // One that connects again and again is written down once.
            let is_known = link.book.borrow().computer(&key).is_some_and(|computer| {
                let since = now().saturating_sub(computer.connected);
                u128::from(since) < WRITTEN_APART.as_millis()
                    && worked.is_none_or(|worked| computer.addresses.first() == Some(&worked))
            });
            let _ = tokio::task::spawn_blocking(move || {
                if is_known {
                    return Ok(());
                }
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
            // Nothing watches the file on a phone.
            if link.is_phone() {
                link.reload();
            }
            let reason = tokio::select! {
                reason = connection.closed() => reason,
                () = link.tell_and_hear(&key, &connection) => connection.closed().await,
            };
            // Whoever dialed: what it said on one connection is not to be
            // undone by what comes late on another.
            if is_refusal(&reason) {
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

    /// While `connection` lasts: tells the computer of `key` where this one
    /// can be found, hears the same of it, and says when the connection goes
    /// from a relay to a direct path or back.
    ///
    /// Each end tells it on a stream of its own that goes one way. A link of
    /// an earlier version opens none, and never looks at this one.
    async fn tell_and_hear(self: &Arc<Self>, key: &PublicKey, connection: &Connection) {
        let tell = async {
            let mut whereabouts = self.whereabouts.subscribe();
            let mut told = None;
            let mut stream = None;
            loop {
                let relays = whereabouts.borrow_and_update().1.clone();
                if told.as_ref() != Some(&relays) {
                    if stream.is_none() {
                        stream = Some(connection.open_uni().await.ok()?);
                    }
                    let names: Vec<_> = relays.iter().map(ToString::to_string).collect();
                    let line = json!({ "relays": names });
                    lines::write(stream.as_mut()?, &line).await.ok()?;
                    told = Some(relays);
                }
                whereabouts.changed().await.ok()?;
            }
        };
        let hear = async {
            loop {
                let stream = connection.accept_uni().await.ok()?;
                self.is_let_in_on(key, connection);
                let mut said = BufReader::new(stream);
                while let Ok(Some(line)) = lines::read(&mut said).await {
                    if line.get("relays").is_some() {
                        self.hears(key, relays_said(&line));
                    }
                }
            }
        };
        let follow = async {
            let mut through = goes_through_relay(connection);
            let mut paths = connection.paths_stream();
            while paths.next().await.is_some() {
                let now = goes_through_relay(connection);
                if now.is_some() && now != through {
                    through = now;
                    self.bump();
                }
            }
        };
        let _: (Option<()>, Option<()>, ()) = tokio::join!(tell, hear, follow);
    }

    /// Takes in where another computer says it can be found: written at once,
    /// or once enough time passed since the last time, the last word alone.
    fn hears(self: &Arc<Self>, key: &PublicKey, relays: Vec<RelayUrl>) {
        let mut whereabouts = lock(&self.said);
        let is_known = self
            .book
            .borrow()
            .computer(key)
            .is_none_or(|computer| computer.relays == relays);
        let now = Instant::now();
        let next = match whereabouts.get_mut(key) {
            Some((_, Some(waiting))) => {
                *waiting = relays;
                return;
            }
            _ if is_known => return,
            Some((next, _)) => (*next).max(now),
            None => now,
        };
        whereabouts.insert(*key, (next + WRITTEN_APART, Some(relays)));
        let (link, key) = (Arc::clone(self), *key);
        tokio::spawn(async move {
            tokio::time::sleep_until(next).await;
            let last = lock(&link.said).get_mut(&key).and_then(|(_, it)| it.take());
            if let Some(relays) = last {
                link.is_found_at(&key, relays).await;
            }
        });
    }

    /// Writes down where another computer says it can be found.
    async fn is_found_at(&self, key: &PublicKey, relays: Vec<RelayUrl>) {
        let known = self.book.borrow().computer(key).cloned();
        if known.is_none_or(|computer| computer.relays == relays) {
            return;
        }
        let (files, key, is_phone) = (self.files.clone(), *key, self.is_phone());
        let _ = tokio::task::spawn_blocking(move || {
            files.change(|book| {
                if let Some(computer) = book.computers.iter_mut().find(|c| c.key == key) {
                    computer.relays = relays;
                }
                if is_phone {
                    book.follow_relays_of_computers();
                }
                Ok(())
            })
        })
        .await;
        if is_phone {
            self.reload();
        }
    }

    /// Tells the paired computers that are not connected where this one can
    /// be found, when that changes: each is dialed once. One that does not
    /// answer is told when it is next connected.
    async fn keep_telling(self: Arc<Self>) {
        let mut whereabouts = self.whereabouts.subscribe();
        let mut told = whereabouts.borrow_and_update().0;
        while whereabouts.changed().await.is_ok() {
            let number = whereabouts.borrow_and_update().0;
            if number == told {
                continue;
            }
            told = number;
            let keys: Vec<PublicKey> = {
                let book = self.book.borrow();
                let connections = lock(&self.connections);
                let away = book.computers.iter().filter(|computer| {
                    !computer.disconnected
                        && !connections
                            .iter()
                            .any(|t| t.key == computer.key && t.way != Way::Git)
                });
                away.map(|computer| computer.key).collect()
            };
            for key in keys {
                tokio::spawn(Arc::clone(&self).tell(key));
            }
        }
    }

    /// Dials a computer for it to be told, and to tell: both ends do as
    /// soon as they are connected. The clients of both hear of it, and those
    /// that had lost the other computer can take the connection; without
    /// any, it ends.
    ///
    /// Nothing is done when somebody dials it already, or has just: the
    /// connection that comes of it tells as much.
    async fn tell(self: Arc<Self>, key: PublicKey) {
        // A phone has nothing to tell, and is not reached.
        let is_phone = |computer: &Computer| computer.phone;
        if self.is_phone() || self.book.borrow().computer(&key).is_some_and(is_phone) {
            return;
        }
        let slot = Arc::clone(lock(&self.outgoing).entry(key).or_default());
        if slot.try_lock().is_err() {
            return;
        }
        drop(slot);
        let Ok(reached) = self.connection_to(&key, false).await else {
            return;
        };
        let connection = reached.connection;
        // Closed meanwhile, it is let go of at once: it holds the port.
        tokio::select! {
            () = tokio::time::sleep(TELLING) => {}
            _ = connection.closed() => return,
        }
        let slot = lock(&self.outgoing).get(&key).cloned();
        let Some(slot) = slot else { return };
        let mut held = slot.lock().await;
        let id = connection.stable_id();
        if held
            .dialed
            .as_ref()
            .is_some_and(|it| !it.used && it.connection.stable_id() == id)
        {
            held.dialed = None;
            connection.close(code(close::TOLD), b"told");
        }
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
                .filter(|computer| !computer.phone)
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
        let Ok(mut hello) = bridge::hello(&mut read).await else {
            return;
        };
        // It was there for as long as it took: a way that is lost meanwhile is
        // news for it, which tries again when it has a reason to.
        let waits = waits_for_daemon(&hello);
        let mut dialed_again = false;
        let why = loop {
            let connection = match self.connection_to(&key, true).await {
                Ok(connection) => connection,
                Err(why) => break why,
            };
            match bridge::open(&mut hello, &mut read, &connection.connection).await {
                Ok(opened) => {
                    self.is_let_in_on(&key, &connection.connection);
                    return bridge::carry_out((read, write), opened, &connection.connection).await;
                }
                // The other end closed it, and it was not known here yet; or
                // this one did, as when its endpoint is bound again: it is
                // dialed as if there had been none. One that refused it before
                // it could say why is asked again, for the reason.
                Err(bridge::NotOpened::Closed(reason))
                    if (connection.kept && !waits
                        || matches!(reason, ConnectionError::LocallyClosed)
                        || is_cut_short(&reason))
                        && !dialed_again
                        && !is_refusal(&reason) =>
                {
                    dialed_again = true;
                }
                Err(bridge::NotOpened::Closed(reason)) => {
                    let why = refused(&name, &reason);
                    // Said of the computer before its client hears it.
                    if is_refusal(&reason) {
                        lock(&self.refusals).insert(key, why.clone());
                        self.bump();
                    }
                    break why;
                }
                Err(bridge::NotOpened::HungUp(why)) => break why,
                Err(bridge::NotOpened::Left) => return,
            }
        };
        bridge::refuse(write, &why).await;
    }

    /// The computer of `key` let this one in on a connection, unless it has
    /// closed it since: what it said before is still read after that, and the
    /// last word is why it closed it.
    fn is_let_in_on(&self, key: &PublicKey, connection: &Connection) {
        let mut refusals = lock(&self.refusals);
        if connection.close_reason().is_none() && refusals.remove(key).is_some() {
            drop(refusals);
            self.bump();
        }
    }

    /// The computer of `key` let this one in: it answered. That a connection
    /// to it was made says nothing of it, for it refuses after that.
    pub(crate) fn is_let_in_by(&self, key: &PublicKey) {
        if lock(&self.refusals).remove(key).is_some() {
            self.bump();
        }
    }

    /// The connection to the computer of `key`, dialed if there is none, for
    /// a client or not.
    async fn connection_to(
        self: &Arc<Self>,
        key: &PublicKey,
        for_client: bool,
    ) -> Result<Reached, String> {
        let slot = Arc::clone(lock(&self.outgoing).entry(*key).or_default());
        let asked = Instant::now();
        let mut held = slot.lock().await;
        if let Some((failed, why)) = &held.failed
            && *failed > asked
        {
            return Err(why.clone());
        }
        if let Some(dialed) = held
            .dialed
            .as_mut()
            .filter(|it| it.connection.close_reason().is_none())
        {
            dialed.used |= for_client;
            return Ok(Reached {
                connection: dialed.connection.clone(),
                kept: true,
            });
        }
        if let Some(why) = self.is_barred(key) {
            return Err(why);
        }
        let Some(computer) = self.book.borrow().computer(key).cloned() else {
            return Err(FORGOTTEN.to_owned());
        };
        let connection = match self.dial(&computer, LINK_ALPN).await {
            Ok(connection) => connection,
            Err(why) => {
                held.failed = Some((Instant::now(), why.clone()));
                return Err(why);
            }
        };
        self.track(key, Way::Out, &connection);
        // The user may have forgotten or disconnected it while it was
        // dialed. Looked at once it is among the connections, so that it is
        // hung up on here or when the book changes.
        self.hang_up_on_strangers();
        if let Some(why) = self.is_barred(key) {
            return Err(why);
        }
        log::info!("connected to {}", computer.name);
        held.dialed = Some(Dialed {
            connection: connection.clone(),
            used: for_client,
        });
        Ok(Reached {
            connection,
            kept: false,
        })
    }

    /// A connection of its own to the computer called `name`, to fetch from
    /// one of its repositories.
    pub(crate) async fn connect_for_git(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<Connection, String> {
        let computer = self
            .book
            .borrow()
            .computers
            .iter()
            .find(|computer| computer.name == name)
            .cloned()
            .ok_or_else(|| format!("no computer called {name} is paired with this one"))?;
        let key = computer.key;
        if let Some(why) = self.is_barred(&key) {
            return Err(why);
        }
        let connection = self.dial(&computer, GIT_ALPN).await?;
        self.track(&key, Way::Git, &connection);
        self.hang_up_on_strangers();
        if let Some(why) = self.is_barred(&key) {
            return Err(why);
        }
        Ok(connection)
    }

    /// Dials a computer by `protocol`. The error is in words for the user.
    async fn dial(&self, computer: &Computer, protocol: &[u8]) -> Result<Connection, String> {
        let key = &computer.key;
        let mut bound = self.endpoint.subscribe();
        let endpoint = self.next_endpoint(&mut bound).await?;
        let mut dialed = self.dial_from(&endpoint, computer, protocol).await;
        // Bound again meanwhile, as when the user has just said that it is
        // reached from anywhere: nothing was asked of the other computer, or
        // the connection goes with the endpoint it was made from.
        while bound.has_changed().unwrap_or(false) {
            if let Some(why) = self.is_barred(key) {
                return Err(why);
            }
            let endpoint = self.next_endpoint(&mut bound).await?;
            dialed = self.dial_from(&endpoint, computer, protocol).await;
        }
        dialed.map_err(|error| {
            if let Some(error) = error {
                log::info!("cannot reach {}: {error}", computer.name);
                return format!("{} cannot be reached: {error}", computer.name);
            }
            if let Some(refused) = lock(&self.refusals).get(key) {
                return format!("{refused}, and it does not answer since");
            }
            if let Some(port) = crate::nearby::heard_port(self, key) {
                return format!(
                    "{}. {}",
                    crate::nearby::behind_a_firewall(&computer.name, port),
                    crate::nearby::opening(port)
                );
            }
            format!(
                "{} does not answer: it may be off, on another network, or not accepting \
                 connections",
                computer.name
            )
        })
    }

    /// Why this computer does not reach the one of `key`, when the user
    /// wants it so.
    fn is_barred(&self, key: &PublicKey) -> Option<String> {
        let book = self.book.borrow();
        let Some(computer) = book.computer(key) else {
            return Some(FORGOTTEN.to_owned());
        };
        if computer.disconnected {
            return Some(format!(
                "{} is disconnected here: connect it again on the page of the computers, or with \
                 `gypaete computer connect {}`",
                computer.name, computer.name
            ));
        }
        book.offline.then(|| {
            "this computer is offline: it reaches the others once it is open or closed again"
                .to_owned()
        })
    }

    /// Dials a computer, and again when it is heard at another address of
    /// the local network meanwhile. The error is `None` when nothing
    /// answered.
    async fn dial_from(
        &self,
        endpoint: &Endpoint,
        computer: &Computer,
        protocol: &[u8],
    ) -> Result<Connection, Option<String>> {
        let until = Instant::now() + DIAL_PATIENCE;
        let mut changed = self.changed.subscribe();
        loop {
            let heard = lock(&self.nearby).get(&computer.key).cloned();
            let mut direct = computer.addresses.clone();
            for address in heard.into_iter().flatten() {
                if !direct.contains(&address) {
                    direct.push(address);
                }
            }
            let elsewhere = changed.wait_for(|_| {
                lock(&self.nearby)
                    .get(&computer.key)
                    .is_some_and(|heard| heard.iter().any(|address| !direct.contains(address)))
            });
            let is_listening = lock(&self.listening).is_some();
            let dialed = async {
                let dialed = self.dial_at(endpoint, computer, &direct, protocol).await;
                // Nobody knows where it is: it may be heard in a moment.
                if direct.is_empty() && is_listening && dialed.is_err() {
                    tokio::time::sleep_until(until).await;
                }
                dialed
            };
            tokio::select! {
                dialed = dialed => return dialed,
                heard = elsewhere, if Instant::now() < until => if heard.is_err() {
                    return Err(None);
                },
            }
        }
    }

    /// Dials a computer: where it was, and where it is heard on the local
    /// network; then, when both use relays, at the one where it was last;
    /// then at all those of its list, for it may have gone to another one
    /// without this computer being told.
    async fn dial_at(
        &self,
        endpoint: &Endpoint,
        computer: &Computer,
        direct: &[SocketAddr],
        protocol: &[u8],
    ) -> Result<Connection, Option<String>> {
        let direct: Vec<TransportAddr> = direct.iter().copied().map(TransportAddr::Ip).collect();
        let uses_relays = matches!(&*self.endpoint.borrow(), Some((bound, _)) if bound.relays);
        let relays = if uses_relays {
            let own = self.book.borrow().relays();
            let told = computer.relays.iter();
            told.filter(|url| relay::may_be_asked(url, &own))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let mut tries = Vec::new();
        if !relays.is_empty() {
            if !direct.is_empty() {
                tries.push((0, DIRECT_FIRST));
            }
            if relays.len() > 1 {
                tries.push((1, LAST_RELAY_FIRST));
            }
        }
        tries.push((relays.len(), DIAL_PATIENCE));
        let mut failed = None;
        for (relays_asked, patience) in tries {
            let relays = relays.iter().take(relays_asked).cloned();
            let target = EndpointAddr::from_parts(
                computer.key,
                direct
                    .iter()
                    .cloned()
                    .chain(relays.map(TransportAddr::Relay)),
            );
            let is_nowhere = target.is_empty();
            // An endpoint that closes waits for the connections being made on
            // it, and answers whoever dials this computer that it is refused:
            // none is made any longer than it takes to close it.
            let connecting = endpoint.closed().run_until(async {
                loop {
                    let connecting = async {
                        let (target, options) = (target.clone(), beside(protocol));
                        let connecting = endpoint.connect_with_opts(target, protocol, options);
                        Ok::<_, ConnectError>(connecting.await?.await?)
                    };
                    match connecting.await {
                        // An endpoint of that computer that is closing, as
                        // when it is opened again: the next one is there in
                        // a moment.
                        Err(error) if is_closing(&error) => {
                            tokio::time::sleep(CLOSING_WAIT).await;
                        }
                        done => return done,
                    }
                }
            });
            match tokio::time::timeout(patience, connecting).await {
                Ok(Some(Ok(connection))) => return Ok(connection),
                Ok(None) => return Err(None),
                // Said as of one that does not answer: nobody knows where it is.
                Ok(Some(Err(_))) if is_nowhere => failed = None,
                Ok(Some(Err(error))) => failed = Some(error.to_string()),
                Err(_) => failed = None,
            }
        }
        Err(failed)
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
        // The phones are told apart: a client would take one of the
        // computers for another daemon to reach (ADR 0070).
        let (phones, computers): (Vec<Value>, Vec<Value>) = book
            .computers
            .iter()
            .map(|computer| {
                let count = |way| {
                    connections
                        .iter()
                        .filter(|t| t.key == computer.key && t.way == way)
                        .count()
                };
                let through_relay = connections
                    .iter()
                    .filter(|t| t.key == computer.key)
                    .filter_map(|t| goes_through_relay(&t.connection))
                    // Directly as soon as one of them does.
                    .reduce(|one, other| one && other);
                json!({
                    "name": computer.name,
                    "through_relay": through_relay,
                    "relays": computer.relays.iter().map(relay::name).collect::<Vec<_>>(),
                    "in": count(Way::In),
                    "out": count(Way::Out),
                    "paired": computer.paired,
                    "connected": computer.connected,
                    "refused": refusals.get(&computer.key),
                    "nearby": nearby.contains_key(&computer.key),
                    "disconnected": computer.disconnected,
                    "phone": computer.phone,
                })
            })
            .partition(|computer| computer["phone"] == json!(true));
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
            "anywhere": book.anywhere,
            "relay": self.relay.borrow().as_ref().map(relay::name),
            "addresses": addresses,
            "computers": computers,
            "phones": phones,
            "build": self.build,
            "name": self.host_name,
            "key": self.public().to_string(),
            "pairable": pairable,
            "seen": accepting && book.local_network && self.is_seen(),
            "spent": self.pages.borrow().are_spent(),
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

/// Why a computer that left the book is not reached.
const FORGOTTEN: &str = "this computer was forgotten";

/// Whether nobody answered but an endpoint that takes no connection any
/// more.
fn is_closing(error: &ConnectError) -> bool {
    let closed = match error {
        ConnectError::Connection { source, .. }
        | ConnectError::Connecting {
            source: ConnectingError::ConnectionError { source, .. },
            ..
        } => source,
        _ => return false,
    };
    matches!(closed, ConnectionError::ConnectionClosed(close)
        if close.error_code == TransportErrorCode::CONNECTION_REFUSED)
}

/// Whether what a connection carries goes through a relay now; `None`
/// before it has any path.
fn goes_through_relay(connection: &Connection) -> Option<bool> {
    let paths = connection.paths();
    let selected = paths.iter().find(|path| path.is_selected())?;
    Some(selected.is_relay())
}

/// The relays another computer says it can be found at. What is not one is
/// left out.
pub(crate) fn relays_said(message: &Value) -> Vec<RelayUrl> {
    let mut relays = Vec::new();
    for relay in message
        .get("relays")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|relay| relay::parse(relay.as_str()?).ok())
    {
        if !relays.contains(&relay) && relays.len() < relay::MOST {
            relays.push(relay);
        }
    }
    relays
}

/// Whether an address is one of this computer on its own networks, and not
/// the one a relay sees it come from: only its own can be bound.
pub(crate) fn is_of_here(address: &SocketAddr) -> bool {
    let address = match address {
        SocketAddr::V4(_) => SocketAddr::new(address.ip(), 0),
        SocketAddr::V6(v6) => {
            let mut any = *v6;
            any.set_port(0);
            any.into()
        }
    };
    std::net::UdpSocket::bind(address).is_ok()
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

/// The address a connection goes to, when it does not go through a relay.
pub(crate) fn address_of(connection: &Connection) -> Option<SocketAddr> {
    let paths = connection.paths();
    let selected = paths.iter().find(|path| path.is_selected())?;
    match selected.remote_addr() {
        TransportAddr::Ip(address) => Some(*address),
        _ => None,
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

/// Whether the other end refused a connection while it was being made: its
/// reason is only sent once both ends have their keys, and was left out.
fn is_cut_short(reason: &ConnectionError) -> bool {
    matches!(reason, ConnectionError::ConnectionClosed(closed)
        if closed.error_code == TransportErrorCode::APPLICATION_ERROR)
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
        reason if is_cut_short(reason) => {
            format!("{name} does not let this computer in, and did not say why")
        }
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
    refusals: Refusals,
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
                self.refusals.say("refused a computer that is disconnected");
                (close::DISCONNECTED, b"disconnected")
            } else if connection.alpn() == PAIR_ALPN {
                self.refusals
                    .say("refused a computer that came to pair: this one is not pairing");
                (close::NOT_PAIRING, b"not pairing")
            } else if connection.alpn() == PAGE_ALPN {
                log::info!("refused a computer that asked to pair: no page takes it");
                (close::NOT_SHOWN, b"not shown")
            } else {
                self.refusals.say("refused a computer it does not know");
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

    #[tokio::test(start_paused = true)]
    async fn the_log_says_seldom_that_strangers_are_refused() {
        let refusals = Refusals::default();
        let said = |times: u32| {
            let lines = (0..times).filter_map(|_| refusals.line("refused"));
            lines.collect::<Vec<_>>()
        };
        assert_eq!(said(1000), ["refused"]);
        tokio::time::sleep(REFUSALS_APART).await;
        assert_eq!(
            said(1000),
            ["refused; and 999 times more since it was last said"]
        );
    }
}
