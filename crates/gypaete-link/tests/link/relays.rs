//! Computers that are not on the same network, and meet at a relay (ADR
//! 0068 and 0069). The relays are those of iroh, run by the test on the
//! loopback interface: no other is ever contacted.
//!
//! Two computers that share no network are made of one that has only the
//! IPv4 of the loopback interface, and one that has only its IPv6.

use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use super::*;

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

/// Each computer has another relay, and dials the other at its own.
#[test]
fn two_computers_on_other_networks_reach_each_other_through_their_relays() {
    let (one, other) = (RelayServer::new(), RelayServer::new());
    let (laptop, desktop) = apart("relays", [&[&one], &[&other]], true);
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
    for (computer, relay) in [(&laptop, &one), (&desktop, &other)] {
        computer.does(&["computer", "relays", "set", &relay.url()]);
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
/// computer and its relay is refused as on the local network.
#[test]
fn a_stranger_who_comes_through_the_relay_is_refused() {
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
    assert!(
        refused.contains("desktop does not know this computer"),
        "{refused}"
    );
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
