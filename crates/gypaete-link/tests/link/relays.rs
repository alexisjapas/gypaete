//! Computers that are not on the same network, and meet at a relay (ADR
//! 0068 and 0069). The relays are those of iroh, run by the test on the
//! loopback interface: no other is ever contacted.
//!
//! Two computers that share no network are made of one that has only the
//! IPv4 of the loopback interface, and one that has only its IPv6.

use std::net::{Shutdown, TcpStream};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::UnixListener;

use iroh::endpoint::{Connection, presets};
use iroh::{Endpoint, EndpointAddr, RelayMap, RelayMode, SecretKey, TransportAddr};
use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use super::*;

#[path = "phones.rs"]
mod phones;

/// How long something that has to be tried several times may take.
const LONG: Duration = Duration::from_secs(60);

/// A relay on this computer, until it is dropped.
struct RelayServer {
    port: u16,
    running: Option<(Runtime, Server)>,
}

impl RelayServer {
    fn new() -> Self {
        let mut relay = Self {
            port: PORTS.1 + 1 + NEXT_PORT.fetch_add(1, Ordering::Relaxed),
            running: None,
        };
        relay.start();
        relay
    }

    fn start(&mut self) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let mut config = ServerConfig::default();
        config.relay = Some(RelayConfig::new(([127, 0, 0, 1], self.port)));
        let server = runtime
            .block_on(Server::spawn(config))
            .expect("the relay starts");
        self.running = Some((runtime, server));
    }

    fn stop(&mut self) {
        if let Some((runtime, server)) = self.running.take() {
            let _ = runtime.block_on(server.shutdown());
            runtime.shutdown_timeout(Duration::from_secs(2));
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// What the link calls it.
    fn name(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// How many connections it was asked for since it started.
    fn asked(&self) -> u64 {
        let (_, server) = self.running.as_ref().expect("it runs");
        server.metrics().server.accepts.get()
    }

    /// Waits until it has so many, which it counts just after the link
    /// knows.
    #[track_caller]
    fn comes_to(&self, wanted: u64) {
        let until = Instant::now() + LONG;
        while self.has() != wanted {
            assert!(Instant::now() < until, "{} at the relay", self.has());
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// How many it has now.
    fn has(&self) -> u64 {
        let (_, server) = self.running.as_ref().expect("it runs");
        let metrics = &server.metrics().server;
        metrics.accepts.get() - metrics.disconnects.get()
    }

    /// How many packets it handed over since it started.
    fn handed_over(&self) -> u64 {
        let (_, server) = self.running.as_ref().expect("it runs");
        server.metrics().server.send_packets_sent.get()
    }
}

impl Drop for RelayServer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Computer {
    fn status(&self) -> Value {
        gypaete_client::ask_link(&self.runtime(), json!({"ask": "status"}))
            .expect("asked")
            .expect("a link runs")
    }

    /// Waits until the link says `what`.
    #[track_caller]
    fn wait_until(&self, what: &str, done: impl Fn(&Value) -> bool) {
        let until = Instant::now() + LONG;
        while !done(&self.status()) {
            assert!(
                Instant::now() < until,
                "{what}: {}\n{}",
                self.status(),
                self.log()
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[track_caller]
    fn waits_at(&self, relay: &RelayServer) {
        self.wait_until(&format!("at the relay {}", relay.name()), |status| {
            status["relay"] == json!(relay.name())
        });
    }

    /// Waits until the other computer told where to find it: at `relay`.
    #[track_caller]
    fn was_told(&self, relay: &RelayServer) {
        self.wait_until("told", |status| {
            status["computers"][0]["relays"][0] == json!(relay.name())
        });
    }

    #[track_caller]
    fn does(&self, args: &[&str]) -> String {
        let done = self.run(args);
        assert!(done.status.success(), "{done:?}");
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    /// Changes the book while its link does not run.
    fn change_book(&self, change: impl FnOnce(&mut Value)) {
        self.does(&["stop"]);
        let mut book: Value = serde_json::from_str(&self.book()).expect("the book");
        change(&mut book);
        self.write_book(&book.to_string());
    }

    /// Takes this computer to another network: it has only the address
    /// `ip`, and no longer knows where the others were.
    fn moves_to(&self, ip: &str) {
        self.change_book(|book| {
            book["bind"] = json!([ip]);
            for computer in book["computers"].as_array_mut().expect("computers") {
                computer["addresses"] = json!([]);
            }
        });
    }
}

/// How the other computer is reached, as `computer list` says it.
fn way_to(computer: &Computer) -> String {
    let listed = computer.does(&["computer", "list"]);
    let line = listed
        .lines()
        .find(|line| line.starts_with("desktop ") || line.starts_with("laptop "));
    line.unwrap_or(&listed).to_owned()
}

/// A laptop and a desktop that were paired side by side, the laptop then
/// going elsewhere. Each has a list of relays of its own, and both said that
/// they reach each other from anywhere, if `anywhere`.
fn apart(test: &str, relays: [&[&RelayServer]; 2], anywhere: bool) -> (Computer, Computer) {
    let laptop = Computer::new(test, "laptop");
    let desktop = Computer::new(test, "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    for (computer, relays) in [&laptop, &desktop].into_iter().zip(relays) {
        let urls: Vec<String> = relays.iter().map(|relay| relay.url()).collect();
        let mut set = vec!["computer", "relays", "set"];
        set.extend(urls.iter().map(String::as_str));
        computer.does(&set);
        if anywhere {
            computer.does(&["computer", "anywhere", "on"]);
        }
    }
    if anywhere {
        laptop.waits_at(relays[0][0]);
        desktop.waits_at(relays[1][0]);
        // Each was told where to find the other.
        laptop.was_told(relays[1][0]);
        desktop.was_told(relays[0][0]);
    }
    laptop.moves_to("::1");
    desktop.moves_to("127.0.0.1");
    laptop.start(None);
    desktop.start(None);
    if anywhere {
        laptop.waits_at(relays[0][0]);
        desktop.waits_at(relays[1][0]);
    }
    (laptop, desktop)
}

/// Each computer waits at another relay, and dials the other at its own.
#[test]
fn two_computers_on_other_networks_reach_each_other_through_their_relays() {
    let (one, other) = (RelayServer::new(), RelayServer::new());
    let (laptop, desktop) = apart("relays", [&[&one, &other], &[&other, &one]], true);
    let to_desktop = laptop.connect_to("desktop").expect("the desktop");
    assert_eq!(to_desktop.list_sessions().expect("its sessions"), []);
    let way = way_to(&laptop);
    assert!(way.contains("through a relay"), "{way}");
    let to_laptop = desktop.connect_to("laptop").expect("the laptop");
    assert_eq!(to_laptop.list_sessions().expect("its sessions"), []);
    let way = way_to(&desktop);
    assert!(way.contains("through a relay"), "{way}");
}

/// Nothing is contacted before the user said so, nor once they said no, nor
/// while this computer lets nobody in or is offline.
#[test]
fn no_relay_is_contacted_unless_the_user_said_so_and_lets_the_others_in() {
    let relay = RelayServer::new();
    let (laptop, desktop) = apart("no-relay", [&[&relay], &[&relay]], false);
    let refused = laptop.connect_to("desktop").expect_err("not reached");
    assert!(refused.contains("does not answer"), "{refused}");
    let listed = laptop.does(&["computer", "list"]);
    assert!(listed.contains("From anywhere?"), "{listed}");
    assert_eq!(relay.asked(), 0);

    laptop.does(&["computer", "anywhere", "on"]);
    laptop.waits_at(&relay);
    relay.comes_to(1);
    let gone = |computer: &Computer| {
        computer.wait_until("at no relay", |status| status["relay"].is_null());
        relay.comes_to(0);
    };
    for (off, on) in [
        (["accept", "off"], ["accept", "on"]),
        (["offline", "on"], ["offline", "off"]),
        (["anywhere", "off"], ["anywhere", "on"]),
    ] {
        laptop.does(&["computer", off[0], off[1]]);
        gone(&laptop);
        let asked = relay.asked();
        // Not even to reach another one that says it is at a relay.
        let _ = laptop.connect_to("desktop");
        assert_eq!(relay.asked(), asked, "{off:?}");
        laptop.does(&["computer", on[0], on[1]]);
        laptop.waits_at(&relay);
    }
    drop(desktop);
}

/// On the same network nothing goes through a relay, whatever is said: and
/// computers that met at one go on without it as soon as they can.
#[test]
fn a_direct_way_is_taken_before_a_relay_and_after() {
    let (one, other) = (RelayServer::new(), RelayServer::new());
    let laptop = Computer::new("direct", "laptop");
    let desktop = Computer::new("direct", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    for (computer, relay, next) in [(&laptop, &one, &other), (&desktop, &other, &one)] {
        computer.does(&["computer", "relays", "set", &relay.url(), &next.url()]);
        computer.does(&["computer", "anywhere", "on"]);
        computer.waits_at(relay);
    }
    laptop.connect_to("desktop").expect("the desktop");
    desktop.connect_to("laptop").expect("the laptop");
    let way = way_to(&laptop);
    assert!(way.contains("directly"), "{way}");
    // Neither looked for the other at its relay.
    one.comes_to(1);
    other.comes_to(1);

    laptop.was_told(&other);
    desktop.was_told(&one);

    // They no longer know where the other one is, and could talk directly.
    laptop.moves_to("127.0.0.1");
    desktop.moves_to("127.0.0.1");
    laptop.start(None);
    desktop.start(None);
    laptop.waits_at(&one);
    desktop.waits_at(&other);
    let kept = laptop
        .connect_to("desktop")
        .unwrap_or_else(|why| panic!("{why}\n{}\n{}", laptop.book(), laptop.log()));
    laptop.wait_until("directly", |status| {
        status["computers"][0]["through_relay"] == false
    });
    assert_eq!(kept.list_sessions().expect("its sessions"), []);
}

/// The first relay of the list that answers is the one that is used: the
/// next one when it fails, and the first again once it works.
#[test]
fn a_relay_that_fails_is_left_for_the_next_and_taken_again_once_it_works() {
    let (mut first, second) = (RelayServer::new(), RelayServer::new());
    let list: &[&RelayServer] = &[&first, &second];
    let (laptop, desktop) = apart("fails", [list, list], true);
    laptop.connect_to("desktop").expect("at the first relay");
    assert_eq!(second.has(), 0);

    first.stop();
    laptop.waits_at(&second);
    desktop.waits_at(&second);
    let until = Instant::now() + LONG;
    while let Err(why) = laptop.connect_to("desktop") {
        assert!(Instant::now() < until, "{why}\n{}", laptop.log());
    }

    first.start();
    laptop.waits_at(&first);
    desktop.waits_at(&first);
    let until = Instant::now() + LONG;
    while let Err(why) = desktop.connect_to("laptop") {
        assert!(Instant::now() < until, "{why}\n{}", desktop.log());
    }
}

/// A computer finds another whose relay changed while they were apart, by
/// the rest of the list it was told.
#[test]
fn a_computer_that_went_to_another_relay_is_found_by_the_list() {
    let (mut first, second) = (RelayServer::new(), RelayServer::new());
    let list: &[&RelayServer] = &[&first, &second];
    let (laptop, desktop) = apart("list", [list, list], true);
    laptop.does(&["stop"]);
    first.stop();
    desktop.waits_at(&second);
    laptop.start(None);
    laptop.waits_at(&second);
    assert!(laptop.book().contains(&first.url()));
    laptop.connect_to("desktop").expect("found at the second");
}

/// Being at a relay gives no right (ADR 0068): who has the key of this
/// computer and its relay is not even answered.
#[test]
fn a_stranger_who_comes_through_the_relay_gets_no_answer() {
    let relay = RelayServer::new();
    let (laptop, _desktop) = apart("stranger", [&[&relay], &[&relay]], true);
    let known: Value = serde_json::from_str(&laptop.book()).expect("the book");
    let laptop_key = &known["computers"][0]["key"];
    let stranger = Computer::new("stranger", "stranger");
    stranger.write_book(
        &json!({
            "accepting": true, "port": stranger.port, "bind": ["::1"], "local_network": false,
            "anywhere": true, "relays": [relay.url()],
            "computers": [{"name": "desktop", "key": laptop_key, "paired": 1,
                           "connected": 0, "addresses": [], "relays": [relay.url()]}],
        })
        .to_string(),
    );
    stranger.start(None);
    stranger.waits_at(&relay);
    let refused = stranger.connect_to("desktop").expect_err("not let in");
    assert!(refused.contains("desktop does not answer"), "{refused}");
    laptop.connect_to("desktop").expect("the laptop is let in");
}

/// Saying that this computer is reached from anywhere binds its endpoint
/// again: the computers that were connected are again at once, relay or not.
#[test]
fn the_connections_come_back_when_the_setting_changes() {
    let laptop = Computer::new("setting", "laptop");
    let desktop = Computer::new("setting", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    // No relay is there.
    laptop.does(&["computer", "relays", "set", "http://127.0.0.1:9"]);
    laptop.connect_to("desktop").expect("the desktop");
    let times = || laptop.log().matches("connected to desktop").count();
    assert_eq!(times(), 1);
    laptop.does(&["computer", "anywhere", "on"]);
    // No client asks for it.
    laptop.wait_until("connected again", |status| {
        times() > 1 && status["accepting"] == true && status["computers"][0]["out"] == 1
    });
    laptop.connect_to("desktop").expect("the desktop again");
}

/// A relay in front of another that hangs up on each connection a moment
/// after it let it in.
struct Unsteady {
    url: String,
    /// How many came.
    came: Arc<AtomicU16>,
    hangs_up: Arc<AtomicBool>,
}

fn hanging_up(relay: &RelayServer) -> Unsteady {
    let port = PORTS.1 + 1 + NEXT_PORT.fetch_add(1, Ordering::Relaxed);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("a port");
    let came = Arc::new(AtomicU16::new(0));
    let hangs_up = Arc::new(AtomicBool::new(true));
    let (counted, does, behind) = (Arc::clone(&came), Arc::clone(&hangs_up), relay.port);
    thread::spawn(move || {
        for one in listener.incoming().flatten() {
            counted.fetch_add(1, Ordering::Relaxed);
            let Ok(other) = TcpStream::connect(("127.0.0.1", behind)) else {
                continue;
            };
            let twice = |stream: &TcpStream| stream.try_clone().expect("a stream");
            for (mut from, mut to) in [(twice(&one), twice(&other)), (twice(&other), twice(&one))] {
                thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
            if !does.load(Ordering::Relaxed) {
                continue;
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(700));
                let _ = one.shutdown(Shutdown::Both);
                let _ = other.shutdown(Shutdown::Both);
            });
        }
    });
    Unsteady {
        url: format!("http://127.0.0.1:{port}/"),
        came,
        hangs_up,
    }
}

/// A relay that lets in and hangs up at once is one that does not work: it
/// is left, and meanwhile a computer that is off is said to be so as soon as
/// any other time.
#[test]
fn a_relay_that_lets_in_and_hangs_up_is_left() {
    let (behind, good) = (RelayServer::new(), RelayServer::new());
    let laptop = Computer::new("cuts", "laptop");
    let desktop = Computer::new("cuts", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    desktop.does(&["stop"]);
    let Unsteady {
        url: cuts, came, ..
    } = hanging_up(&behind);
    laptop.does(&["computer", "relays", "set", &cuts, &good.url()]);
    laptop.change_book(|book| book["computers"][0]["relays"] = json!([good.url()]));
    laptop.start(None);
    laptop.does(&["computer", "anywhere", "on"]);
    let asked = Instant::now();
    laptop
        .connect_to("desktop")
        .map(|_| ())
        .expect_err("it is off");
    assert!(
        asked.elapsed() < Duration::from_secs(30),
        "{:?}",
        asked.elapsed()
    );
    laptop.waits_at(&good);
    assert!(came.load(Ordering::Relaxed) >= 3, "not at the first cut");

    // Alone in the list, it is left too, and tried again later. iroh still
    // goes to one that it left for a minute.
    laptop.does(&["computer", "relays", "set", &cuts]);
    laptop.wait_until("left", |status| {
        status["relay"].is_null() && laptop.log().matches("lets in and hangs up").count() > 1
    });
}

/// However often the relays were tried in vain, this computer is at one again
/// once it works: the only one of a list, or the second behind one that never
/// does.
#[test]
fn a_relay_that_works_again_after_many_tries_is_gone_back_to() {
    let behind = RelayServer::new();
    let mut good = RelayServer::new();
    for alone in [true, false] {
        let name = if alone { "back-alone" } else { "back-second" };
        let laptop = Computer::new(name, "laptop");
        let desktop = Computer::new(name, "desktop");
        pair(&laptop, "laptop", &desktop, "desktop");
        laptop.does(&["stop"]);
        let first = hanging_up(&behind);
        let (one, second) = (first.url.clone(), good.url());
        let list = if alone { vec![one] } else { vec![one, second] };
        laptop.change_book(|book| {
            book["anywhere"] = json!(true);
            book["relays"] = json!(list);
        });
        // Its waits are of milliseconds.
        let mut link = laptop
            .command(&["run"])
            .env("GYPAETE_LINK_RELAY_WAIT_MS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(laptop.root.join("link.err")).expect("a log"))
            .spawn()
            .expect("start the link");
        let until = Instant::now() + LONG;
        let many = 13;
        let vain = if alone {
            "lets in and hangs up"
        } else {
            "still does not work"
        };
        while laptop.log().matches(vain).count() < many {
            assert!(Instant::now() < until, "{}", laptop.log());
            thread::sleep(Duration::from_millis(50));
        }
        if alone {
            first.hangs_up.store(false, Ordering::Relaxed);
            laptop.wait_until("at it", |status| status["relay"].is_string());
        } else {
            laptop.waits_at(&good);
            good.stop();
            laptop.wait_until("at none", |status| {
                status["relay"].is_null() && laptop.log().contains("no relay of the list answers")
            });
            good.start();
            laptop.waits_at(&good);
        }
        laptop.does(&["stop"]);
        link.wait().expect("it ends");
    }
}

/// What a paired computer says of relays does not have this one ask
/// anything of its own network, unless the user has the relay in the list.
#[test]
fn a_relay_of_this_network_that_another_computer_names_is_not_contacted() {
    let (own, named) = (RelayServer::new(), RelayServer::new());
    let laptop = Computer::new("named", "laptop");
    let desktop = Computer::new("named", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.does(&["computer", "relays", "set", &own.url()]);
    laptop.does(&["computer", "anywhere", "on"]);
    desktop.does(&["computer", "relays", "set", &named.url()]);
    desktop.does(&["computer", "anywhere", "on"]);
    laptop.was_told(&named);
    laptop.moves_to("::1");
    desktop.moves_to("127.0.0.1");
    laptop.start(None);
    desktop.start(None);
    laptop.waits_at(&own);
    desktop.waits_at(&named);
    named.comes_to(1);
    let asked = named.asked();
    laptop
        .connect_to("desktop")
        .map(|_| ())
        .expect_err("not looked for there");
    assert_eq!(named.asked(), asked);
    laptop.does(&["computer", "relays", "set", &own.url(), &named.url()]);
    laptop.connect_to("desktop").expect("found there");
}

/// The key of a computer of the tests, for what a changed program would do
/// with it.
fn secret_of(computer: &Computer) -> SecretKey {
    let bytes = fs::read(computer.data().join("computer.key")).expect("the key");
    SecretKey::from_bytes(&bytes.try_into().expect("32 bytes"))
}

fn runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime")
}

/// Somebody nobody knows, at `relay`.
async fn stranger_at(relay: &RelayServer) -> Endpoint {
    with_key_at(SecretKey::generate(), relay).await
}

async fn with_key_at(key: SecretKey, relay: &RelayServer) -> Endpoint {
    let relays = RelayMap::from(relay.url().parse::<iroh::RelayUrl>().expect("a relay"));
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(RelayMode::Custom(relays))
        .bind()
        .await
        .expect("an endpoint");
    endpoint.online().await;
    endpoint
}

async fn knocks(
    stranger: &Endpoint,
    computer: &EndpointAddr,
    protocol: &[u8],
) -> Option<Connection> {
    let knocked = stranger.connect(computer.clone(), protocol);
    let heard = tokio::time::timeout(Duration::from_secs(5), knocked).await;
    heard.ok()?.ok()
}

/// A computer in its place at `relay`, as a stranger who has its key and
/// knows the relay dials it.
fn at(computer: &Computer, relay: &RelayServer) -> EndpointAddr {
    let relay = TransportAddr::Relay(relay.url().parse().expect("a relay"));
    EndpointAddr::from_parts(secret_of(computer).public(), [relay])
}

/// Two computers are paired in front of both: a stranger who comes through a
/// relay is not one of them, and does not end what waits.
#[test]
fn a_stranger_who_comes_through_the_relay_does_not_end_a_pairing() {
    let relay = RelayServer::new();
    let laptop = Computer::new("ends", "laptop");
    let desktop = Computer::new("ends", "desktop");
    let attic = Computer::new("ends", "attic");
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.does(&["computer", "relays", "set", &relay.url()]);
    laptop.does(&["computer", "anywhere", "on"]);
    laptop.waits_at(&relay);
    let mut waits = laptop.pair(&["--name", "attic"]);
    let line = waits.line();
    runtime().block_on(async {
        let to = at(&laptop, &relay);
        let stranger = stranger_at(&relay).await;
        let heard = knocks(&stranger, &to, b"gypaete/pair/1").await;
        assert!(heard.is_none(), "a stranger is heard");
        stranger.close().await;
    });
    let mut joining = attic.pair(&["with", &line, "--name", "laptop"]);
    assert_eq!(waits.code(), joining.code());
    waits.answer("yes");
    joining.answer("yes");
    assert!(waits.ended() && joining.ended());
}

/// A way to the port `to` of 127.0.0.1 that takes a while, from the IPv6 of
/// the loopback interface.
fn slow_way(to: u16) -> SocketAddr {
    let way = Arc::new(UdpSocket::bind("[::1]:0").expect("a port"));
    let at = way.local_addr().expect("its address");
    thread::spawn(move || {
        let mut ways: Vec<(SocketAddr, Arc<UdpSocket>)> = Vec::new();
        let mut buffer = [0; 65_535];
        while let Ok((read, from)) = way.recv_from(&mut buffer) {
            let known = ways.iter().find(|(who, _)| *who == from);
            let there = match known {
                Some((_, there)) => Arc::clone(there),
                None => {
                    let there = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("a port"));
                    there.connect(("127.0.0.1", to)).expect("the port");
                    ways.push((from, Arc::clone(&there)));
                    let (back, way) = (Arc::clone(&there), Arc::clone(&way));
                    thread::spawn(move || {
                        let mut buffer = [0; 65_535];
                        while let Ok(read) = back.recv(&mut buffer) {
                            let way = Arc::clone(&way);
                            late(&buffer[..read], move |packet| {
                                let _ = way.send_to(packet, from);
                            });
                        }
                    });
                    there
                }
            };
            late(&buffer[..read], move |packet| {
                let _ = there.send(packet);
            });
        }
    });
    at
}

fn late(packet: &[u8], send: impl FnOnce(&[u8]) + Send + 'static) {
    let packet = packet.to_vec();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        send(&packet);
    });
}

/// A computer that already knows the relay of the one it is paired with
/// again dials it by both ways: its packets that come first, through the
/// relay, do not end the pairing, whichever of the two forgot the other.
#[test]
fn computers_are_paired_again_though_the_relay_is_the_faster_way() {
    let relay = RelayServer::new();
    let (laptop, desktop) = apart("again", [&[&relay], &[&relay]], true);
    // Each has another one too, and so stays at the relay.
    for computer in [&laptop, &desktop] {
        computer.change_book(|book| {
            let mut other = book["computers"][0].clone();
            other["name"] = json!("attic");
            other["key"] = json!(key_of_nobody());
            let computers = book["computers"].as_array_mut().expect("computers");
            computers.push(other);
        });
        computer.start(None);
        computer.waits_at(&relay);
    }
    for (forgets, forgotten) in [(&desktop, "laptop"), (&laptop, "desktop")] {
        laptop.connect_to("desktop").expect("the desktop");
        forgets.does(&["computer", "forget", forgotten]);
        let mut waits = desktop.pair(&["--name", "laptop"]);
        let here = format!("127.0.0.1:{}", desktop.port);
        let line = waits.line();
        assert!(line.contains(&here), "{line}");
        let line = line.replace(&here, &slow_way(desktop.port).to_string());
        let mut joins = laptop.pair(&["with", &line, "--name", "desktop"]);
        assert_eq!(waits.code(), joins.code());
        waits.answer("yes");
        joins.answer("yes");
        assert!(waits.ended() && joins.ended());
    }
    laptop.connect_to("desktop").expect("paired again");
}

/// A stranger who comes again and again is sent nothing at all, thus no
/// address of this computer, and the computers that are paired are let in
/// meanwhile.
#[test]
fn a_stranger_who_insists_is_sent_nothing_and_holds_up_nobody() {
    const TRIES: u64 = 200;
    let relay = RelayServer::new();
    let (laptop, desktop) = apart("insists", [&[&relay], &[&relay]], true);
    let to = at(&laptop, &relay);
    let runtime = runtime();
    let before = relay.handed_over();
    let tries = runtime.spawn({
        let stranger = runtime.block_on(stranger_at(&relay));
        let to = to.clone();
        async move {
            let mut tries = tokio::task::JoinSet::new();
            for _ in 0..TRIES {
                let (stranger, to) = (stranger.clone(), to.clone());
                tries.spawn(async move {
                    let heard = knocks(&stranger, &to, b"gypaete/link/1").await;
                    heard.is_some()
                });
            }
            let heard = tries.join_all().await.into_iter().filter(|heard| *heard);
            let heard = heard.count();
            let known = stranger.remote_info(to.id).await;
            let addresses = known.map_or(0, |known| {
                let known = known.addrs();
                known.filter(|known| known.addr().is_ip()).count()
            });
            let sent = stranger.metrics().socket.recv_data_relay.get();
            stranger.close().await;
            (heard, addresses, sent)
        }
    });
    desktop.connect_to("laptop").expect("it is paired");
    let (heard, addresses, sent) = runtime.block_on(tries).expect("the tries end");
    assert_eq!(
        (heard, addresses, sent),
        (0, 0, 0),
        "heard, addresses, bytes"
    );
    let came = relay.handed_over() - before;
    assert!(came >= TRIES, "only {came} packets came to the laptop");
    let said = laptop.log().matches("gave no answer to a computer").count();
    assert!((1..=2).contains(&said), "{said} lines in the log");

    // The same count sees what one that is paired is sent.
    desktop.does(&["stop"]);
    let sent = runtime.block_on(async {
        let paired = with_key_at(secret_of(&desktop), &relay).await;
        let heard = knocks(&paired, &to, b"gypaete/link/1").await;
        assert!(heard.is_some(), "a paired computer is not heard");
        let sent = paired.metrics().socket.recv_data_relay.get();
        paired.close().await;
        sent
    });
    assert!(sent > 0);
}

/// A computer that was just paired is let in through a relay by one that was
/// there before, and goes on.
#[test]
fn a_computer_that_was_just_paired_gets_in_through_the_relay() {
    let relay = RelayServer::new();
    let laptop = Computer::new("just", "laptop");
    let desktop = Computer::new("just", "desktop");
    let attic = Computer::new("just", "attic");
    pair(&desktop, "desktop", &attic, "attic");
    for computer in [&laptop, &desktop] {
        computer.start(None);
        computer.does(&["computer", "relays", "set", &relay.url()]);
        computer.does(&["computer", "anywhere", "on"]);
    }
    desktop.waits_at(&relay);
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.waits_at(&relay);
    laptop.was_told(&relay);
    laptop.moves_to("::1");
    laptop.connect_to("desktop").expect("just paired");
    let way = way_to(&laptop);
    assert!(way.contains("through a relay"), "{way}");
}

/// One that gets no answer because it is not in the list is heard once it
/// is, without dialing again.
#[test]
fn a_computer_listed_while_it_dials_through_the_relay_gets_in() {
    let relay = RelayServer::new();
    let (laptop, desktop) = apart("listed", [&[&relay], &[&relay]], true);
    let with = laptop.book();
    laptop.change_book(|book| book["computers"][0]["key"] = json!(key_of_nobody()));
    laptop.start(None);
    laptop.waits_at(&relay);
    thread::scope(|scope| {
        let reaching = scope.spawn(|| desktop.connect_to("laptop").map(|_| ()));
        laptop.wait_until("it comes", |_| {
            laptop.log().contains("gave no answer to a computer")
        });
        assert!(!reaching.is_finished());
        laptop.write_book(&with);
        reaching.join().expect("it ends").expect("let in");
    });
}

fn key_of_nobody() -> String {
    SecretKey::generate().public().to_string()
}

/// A paired computer can say where it is as often as it likes: the book is
/// not written each time.
#[test]
fn a_computer_that_says_where_it_is_without_end_has_it_written_seldom() {
    let laptop = Computer::new("flood", "laptop");
    let desktop = Computer::new("flood", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    desktop.does(&["stop"]);
    let to = EndpointAddr::from_parts(
        secret_of(&laptop).public(),
        [TransportAddr::Ip(([127, 0, 0, 1], laptop.port).into())],
    );
    let secret = secret_of(&desktop);
    let written = || {
        let book = fs::metadata(laptop.data().join("computers.json")).expect("the book");
        (book.ino(), book.mtime_nsec())
    };
    let times = runtime().block_on(async {
        let desktop = Endpoint::builder(presets::Minimal)
            .secret_key(secret)
            .bind()
            .await
            .expect("an endpoint");
        let connection = knocks(&desktop, &to, b"gypaete/link/1")
            .await
            .expect("let in");
        let mut says = connection.open_uni().await.expect("a stream");
        let until = Instant::now() + Duration::from_secs(5);
        let (mut times, mut last, mut n) = (0, written(), 0);
        while Instant::now() < until {
            n += 1;
            let line = json!({"relays": [format!("https://r{n}.example.org")]});
            says.write_all(format!("{line}\n").as_bytes())
                .await
                .expect("said");
            tokio::time::sleep(Duration::from_millis(2)).await;
            let now = written();
            if now != last {
                (times, last) = (times + 1, now);
            }
        }
        desktop.close().await;
        times
    });
    assert!((1..=3).contains(&times), "written {times} times in 5 s");
    assert!(laptop.book().contains(".example.org"), "{}", laptop.book());
}

/// A computer that is forgotten while it is dialed is not reached once it
/// answers.
#[test]
fn a_computer_forgotten_while_it_is_dialed_is_hung_up_on() {
    let laptop = Computer::new("while", "laptop");
    let desktop = Computer::new("while", "desktop");
    let attic = Computer::new("while", "attic");
    // With another one, the endpoint stays as it is.
    pair(&laptop, "laptop", &attic, "attic");
    pair(&laptop, "laptop", &desktop, "desktop");
    let lock = fs::read_to_string(desktop.runtime().link_lock()).expect("the lock");
    let link = lock.lines().last().expect("a process").trim().to_owned();
    let signal = |signal: &str| {
        let sent = Command::new("kill").args([signal, &link]).status();
        assert!(sent.expect("kill").success());
    };
    laptop.does(&["stop"]);
    laptop.start(None);
    signal("-STOP");
    let runtime = laptop.runtime();
    let reaching = thread::spawn(move || {
        Client::connect_to_computer(&runtime, "desktop", Path::new(LINK), "tests", |_| {})
            .map(|_| ())
            .map_err(|error| report(&error))
    });
    thread::sleep(Duration::from_millis(1500));
    laptop.does(&["computer", "forget", "desktop"]);
    signal("-CONT");
    let refused = reaching.join().expect("it ends").expect_err("forgotten");
    assert!(refused.contains("forgotten"), "{refused}");
    desktop.wait_until("hung up on", |status| status["computers"][0]["in"] == 0);
}

/// The link of an earlier version, which still runs after an update, would
/// forget what the user says of relays: they are told, and nothing changes.
#[test]
fn an_earlier_link_that_runs_is_said_and_nothing_is_changed() {
    let laptop = Computer::new("earlier", "laptop");
    let listener = UnixListener::bind(laptop.runtime().link_socket()).expect("a socket");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut asked = String::new();
            let _ = BufReader::new(&stream).read_line(&mut asked);
            let _ = writeln!(stream, r#"{{"accepting": true, "computers": []}}"#);
        }
    });
    let before = laptop.book();
    for args in [
        &["computer", "anywhere", "on"][..],
        &["computer", "relays", "set", "https://relay.example.org"],
    ] {
        let done = laptop.run(args);
        assert!(!done.status.success(), "{done:?}");
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains("gypaete daemon restart"), "{said}");
        assert_eq!(laptop.book(), before);
    }
    fs::remove_file(laptop.runtime().link_socket()).expect("it goes");
}

/// A connection made only to tell the others where this computer is does not
/// hold the port once it is closed.
#[test]
fn a_computer_closed_just_after_it_told_the_others_opens_again_at_once() {
    let laptop = Computer::new("told", "laptop");
    let desktop = Computer::new("told", "desktop");
    pair(&laptop, "laptop", &desktop, "desktop");
    laptop.does(&["computer", "relays", "set", "http://127.0.0.1:9"]);
    laptop.does(&["computer", "anywhere", "on"]);
    laptop.wait_until("connected to tell", |status| {
        status["computers"][0]["out"] == 1
    });
    laptop.does(&["computer", "accept", "off"]);
    laptop.wait_until("closed", |status| status["accepting"] == false);
    laptop.does(&["computer", "accept", "on"]);
    let asked = Instant::now();
    laptop.wait_until("open", |status| status["accepting"] == true);
    let waited = asked.elapsed();
    assert!(waited < Duration::from_secs(10), "after {waited:?}");
}
