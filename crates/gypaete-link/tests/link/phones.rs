//! A phone, which runs the link inside its application (ADR 0070): here,
//! inside the test. What matters is that only who read the code is asked
//! about, and that a phone lets nobody in.

use gypaete_client::{ClientError, LinkStatus, Pairing, PairingNews, ask_link};
use gypaete_link::PhoneLink;

use super::*;

/// A phone with directories of its own, on the loopback interface.
struct Phone {
    root: PathBuf,
    link: Option<PhoneLink>,
}

impl Phone {
    /// A phone that has only the address `ip`.
    fn new(test: &str, ip: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("gypaete-link-{}-{test}-ph", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut phone = Self { root, link: None };
        phone.write_book(&json!({
            "accepting": true, "bind": [ip], "local_network": false, "computers": [],
        }));
        phone.start();
        phone
    }

    fn write_book(&self, book: &serde_json::Value) {
        fs::create_dir_all(self.root.join("data")).expect("its directory");
        fs::set_permissions(self.root.join("data"), fs::Permissions::from_mode(0o700))
            .expect("its own");
        let path = self.root.join("data/computers.json");
        fs::write(&path, book.to_string()).expect("its book");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("its own");
    }

    fn book(&self) -> serde_json::Value {
        let text = fs::read_to_string(self.root.join("data/computers.json")).expect("its book");
        serde_json::from_str(&text).expect("JSON")
    }

    fn start(&mut self) {
        self.link = Some(
            PhoneLink::start(self.runtime(), self.root.join("data"), "Pixel 9").expect("it starts"),
        );
    }

    fn link(&self) -> &PhoneLink {
        self.link.as_ref().expect("it runs")
    }

    fn runtime(&self) -> RuntimeDir {
        RuntimeDir::new(self.root.join("run"))
    }

    fn join(&self, line: &str) -> (Pairing, mpsc::Receiver<PairingNews>) {
        let (sender, told) = mpsc::channel();
        let pairing = Pairing::join(&self.runtime(), Path::new(""), line, move |news| {
            let _ = sender.send(news);
        })
        .expect("joining");
        (pairing, told)
    }

    /// The daemon of a computer, as the application reaches it.
    fn connect_to(&self, computer: &str) -> Result<Client, String> {
        Client::connect_to_computer(&self.runtime(), computer, Path::new(""), "a phone", |_| {})
            .map_err(|error| report(&error))
    }

    fn status(&self) -> serde_json::Value {
        ask_link(&self.runtime(), json!({"ask": "status"}))
            .expect("asked")
            .expect("it runs")
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        drop(self.link.take());
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn next(told: &mpsc::Receiver<PairingNews>) -> PairingNews {
    told.recv_timeout(PATIENCE).expect("the pairing goes on")
}

/// The computer shows a code: returns the pairing, what it says from then
/// on, and the line that is in the code.
fn code_of(computer: &Computer) -> (Pairing, mpsc::Receiver<PairingNews>, String) {
    computer.start(None);
    let (sender, told) = mpsc::channel();
    let asked = Pairing::ask_a_phone(&computer.runtime(), Path::new(LINK), move |news| {
        let _ = sender.send(news);
    })
    .expect("asked");
    let PairingNews::Waiting { line, .. } = next(&told) else {
        panic!("the code first");
    };
    (asked, told, line)
}

/// Pairs a phone: the user says yes on the computer alone.
#[track_caller]
fn pair_phone(computer: &Computer, phone: &Phone) {
    let (asked, told, line) = code_of(computer);
    let (_joining, joined) = phone.join(&line);
    let Ok(PairingNews::Code { code, from }) = told.recv_timeout(PATIENCE) else {
        panic!(
            "no digits for {line}: {:?}\n{}",
            joined.try_recv(),
            computer.log()
        );
    };
    assert_eq!(from, "Pixel-9");
    let PairingNews::Code { code: same, .. } = next(&joined) else {
        panic!("the digits, on the phone");
    };
    assert_eq!(code, same);
    asked.answer(true).expect("yes on the computer");
    for told in [&told, &joined] {
        let news = next(told);
        let PairingNews::Paired { confirmed, .. } = news else {
            panic!("{news:?}\n{}", computer.log());
        };
        assert!(confirmed);
    }
}

fn name_of(computer: &Computer) -> String {
    status(computer)["name"].as_str().expect("its name").into()
}

#[test]
fn a_phone_that_read_the_code_reaches_the_computer_and_is_not_reached() {
    let desktop = Computer::new("phone", "desktop");
    let mut phone = Phone::new("phone", "127.0.0.1");
    pair_phone(&desktop, &phone);

    let name = name_of(&desktop);
    let client = phone.connect_to(&name).expect("the desktop");
    assert_eq!(client.list_sessions().expect("its sessions"), []);

    // It is a phone there, and no computer that a client would try.
    let said = LinkStatus::from_json(&status(&desktop)).expect("a status");
    assert!(said.computers.is_empty(), "{said:?}");
    let phones = said.phones.expect("this link knows of phones");
    assert_eq!(phones.len(), 1);
    assert_eq!(phones[0].name, "Pixel-9");
    assert!(phones[0].is_connected());
    assert!(!desktop.runtime().path().join("computers/Pixel-9").exists());
    let listed = desktop.run(&["computer", "list"]);
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.contains("phone: it reaches this one"), "{listed}");
    // The phone lets nobody in, whatever its book said at first.
    assert_eq!(phone.status()["accepting"], false);
    assert_eq!(phone.book()["accepting"], false);

    // It is paired still once the application starts again.
    drop(client);
    drop(phone.link.take());
    phone.start();
    phone.connect_to(&name).expect("the desktop again");

    // Forgotten on the computer, it gets in no more.
    let gone = desktop.run(&["computer", "forget", "Pixel-9"]);
    assert!(gone.status.success(), "{gone:?}");
    phone.connect_to(&name).expect_err("it was forgotten");
}

#[test]
fn a_phone_out_of_sight_keeps_no_connection_and_has_it_back() {
    let desktop = Computer::new("phone-rest", "desktop");
    let phone = Phone::new("phone-rest", "127.0.0.1");
    pair_phone(&desktop, &phone);
    let name = name_of(&desktop);
    let client = phone.connect_to(&name).expect("the desktop");

    phone.link().rest(true);
    wait_for_status(&desktop, "the phone is gone", |status| {
        status["phones"][0]["in"] == 0
    });
    let deadline = Instant::now() + PATIENCE;
    while !is_closed(&client) {
        assert!(Instant::now() < deadline, "the client is told");
        thread::sleep(Duration::from_millis(20));
    }
    phone.link().rest(false);
    phone.connect_to(&name).expect("the desktop again");
}

/// The code holds the secret, and the computer waits for who has it.
#[test]
fn a_phone_with_another_secret_is_refused_and_one_refused_by_the_user_is_not_kept() {
    let desktop = Computer::new("phone-no", "desktop");
    let phone = Phone::new("phone-no", "127.0.0.1");
    let (_asked, told, line) = code_of(&desktop);
    let (before, secret) = line.split_once('#').expect("a secret");
    let other: String = secret.chars().rev().collect();
    assert_ne!(other, secret);
    let (_joining, joined) = phone.join(&format!("{before}#{other}"));
    for told in [&told, &joined] {
        let ended = next(told);
        assert!(matches!(ended, PairingNews::Ended { .. }), "{ended:?}");
    }

    let (asked, told, line) = code_of(&desktop);
    let (_joining, joined) = phone.join(&line);
    assert!(matches!(next(&told), PairingNews::Code { .. }));
    assert!(matches!(next(&joined), PairingNews::Code { .. }));
    asked.answer(false).expect("no on the computer");
    for told in [&told, &joined] {
        let ended = next(told);
        assert!(matches!(ended, PairingNews::Ended { .. }), "{ended:?}");
    }
    assert!(!desktop.book().contains("\"key\""), "{}", desktop.book());
    assert_eq!(phone.book()["computers"], json!([]));
}

/// A phone that is not at home reads the code all the same, and comes back
/// through the relay of the computer: it was told of no other.
#[test]
fn a_phone_on_another_network_is_paired_and_comes_in_through_the_relay() {
    let relay = RelayServer::new();
    let desktop = Computer::new("phone-relay", "desktop");
    desktop.does(&["computer", "relays", "set", &relay.url()]);
    desktop.does(&["computer", "anywhere", "on"]);
    // At a relay before any computer is paired: only once the code is shown.
    let (asked, told, _) = code_of(&desktop);
    drop((asked, told));
    let phone = Phone::new("phone-relay", "::1");
    assert_eq!(phone.status()["relay"], serde_json::Value::Null);
    pair_phone(&desktop, &phone);
    let name = name_of(&desktop);
    let client = phone.connect_to(&name).expect("the desktop");
    assert_eq!(client.list_sessions().expect("its sessions"), []);
    let said = LinkStatus::from_json(&phone.status()).expect("a status");
    assert_eq!(said.computers[0].through_relay, Some(true));
}

/// While a code is shown, a stranger who comes through the relay is heard:
/// without the secret, that gives it nothing.
#[test]
fn a_stranger_at_the_relay_gets_nothing_from_a_code_that_is_shown() {
    let relay = RelayServer::new();
    let desktop = Computer::new("phone-stranger", "desktop");
    desktop.does(&["computer", "relays", "set", &relay.url()]);
    desktop.does(&["computer", "anywhere", "on"]);
    let phone = Phone::new("phone-stranger", "127.0.0.1");
    pair_phone(&desktop, &phone);
    desktop.waits_at(&relay);

    let (_asked, told, line) = code_of(&desktop);
    desktop.waits_at(&relay);
    runtime().block_on(async {
        let to = at(&desktop, &relay);
        let stranger = stranger_at(&relay).await;
        for protocol in [
            "gypaete/link/1",
            "gypaete/link/2",
            "gypaete/git/1",
            "gypaete/pair/2",
        ] {
            let Some(connection) = knocks(&stranger, &to, protocol.as_bytes()).await else {
                continue;
            };
            let closed = tokio::time::timeout(Duration::from_secs(5), connection.closed()).await;
            assert!(closed.is_ok(), "{protocol}: a stranger is kept");
        }
        // One that asks to pair and has no secret is not shown to the user.
        if let Some(connection) = knocks(&stranger, &to, b"gypaete/pair/1").await {
            let (mut send, _recv) = connection.open_bi().await.expect("a stream");
            let hello = json!({"name": "stranger", "commitment": "00"});
            send.write_all(format!("{hello}\n").as_bytes())
                .await
                .expect("said");
            let closed = tokio::time::timeout(Duration::from_secs(5), connection.closed()).await;
            assert!(closed.is_ok(), "a stranger without the secret is kept");
        }
        stranger.close().await;
    });
    // And the code still waits for the phone.
    let (_joining, _joined) = phone.join(&line);
    assert!(matches!(next(&told), PairingNews::Code { .. }));
}

/// The application goes to a computer as soon as the list has it, which is
/// before its user is told that they are paired.
#[test]
fn a_phone_that_goes_to_the_computer_at_once_is_let_in() {
    let desktop = Computer::new("phone-at-once", "desktop");
    let phone = Phone::new("phone-at-once", "127.0.0.1");
    let name = name_of(&desktop);
    let runtime = phone.runtime();
    thread::scope(|scope| {
        let reached = scope.spawn(|| {
            let since = Instant::now();
            loop {
                let program = Path::new("");
                match Client::connect_to_computer(&runtime, &name, program, "a phone", |_| {}) {
                    // Its socket is not there yet. Any other refusal is one
                    // of the computer.
                    Err(ClientError::NoSuchComputer(_)) if since.elapsed() < PATIENCE => {
                        thread::yield_now();
                    }
                    reached => return reached.map(drop).map_err(|error| report(&error)),
                }
            }
        });
        pair_phone(&desktop, &phone);
        reached.join().expect("no panic").expect("let in at once");
    });
}
