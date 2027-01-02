//! Pairing two computers (ADR 0051), in front of the user on both.
//!
//! It is asked for on one computer, which shows a line of text for two
//! minutes, and accepted on the other, which connects to it with that line.
//! Each end then knows the key of the other from the handshake. Both show
//! six digits made from the two keys and a number of each (see `code`); the
//! user checks that they are the same and says so on both. Only then does
//! each computer keep the key of the other. A refusal on either, a code
//! that differs, or two minutes that pass, end it, and nothing is kept.
//!
//! On a local network, a computer whose page "Computers" is shown is asked
//! without a line and with nothing asked for there first (ADR 0067, see
//! `page`): the rest is the same, less the secret.
//!
//! A phone reads the line as a code, with its camera (ADR 0070). What it
//! read says which computer it has to reach, so that its user has nothing to
//! compare there: it says yes by itself, and the user says it on the
//! computer.
//!
//! What the two ends say to each other, as lines of JSON on one stream:
//!
//! - the end that joins: its name, the hash of its number, the secret of
//!   the line if it was given one, where it accepts connections, and
//!   whether it is a phone;
//! - the end that was asked: `refused` and why, or its name, its number,
//!   and where it accepts connections;
//! - the end that joins: its number;
//! - each end, once its user said: `answer`, yes or no;
//! - each end, once both said yes and it kept the other: `kept`.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use gypaete_proto::local::is_computer_name;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, TransportAddr};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncReadExt, AsyncWrite, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::book::{Book, Computer, now};
use crate::code::{self, Code, Line, Nonce, Secret};
use crate::lines::{self, text};
use crate::link::{Link, PAGE_ALPN, PAIR_ALPN, close, code as close_code, relays_said};
use crate::nearby;
use crate::page::{Turn, hear_user};

/// How long pairing waits for the other computer and for the user.
pub(crate) const PATIENCE: Duration = Duration::from_secs(120);

/// How long an end that kept the other waits to hear that the other kept
/// it too.
const KEPT_PATIENCE: Duration = Duration::from_secs(10);

/// How long the other end is given for its number, which no user is asked for.
const NUMBER_PATIENCE: Duration = Duration::from_secs(10);

/// How long a connection to the other computer is tried.
const REACH_PATIENCE: Duration = Duration::from_secs(15);

/// How long a computer that asks another one, which asks it at the same
/// time, still waits for the answer to its own request.
const BOTH_PATIENCE: Duration = Duration::from_secs(1);

/// How long a pairing waits. The tests of a debug build shorten it with
/// `GYPAETE_LINK_PAIRING_SECONDS`, which can never make it longer.
pub(crate) fn patience() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(seconds) = std::env::var("GYPAETE_LINK_PAIRING_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
    {
        return Duration::from_secs(seconds).min(PATIENCE);
    }
    PATIENCE
}

/// The pairing asked for on this computer, while it waits for the other.
pub(crate) struct Window {
    secret: Secret,
    deadline: Instant,
    /// Where the attempts are told, until one goes as far as a code: no
    /// other is let in after it.
    events: Option<mpsc::Sender<Event>>,
    /// What the user wants to call the other computer.
    name: Option<String>,
    /// The line is shown as a code for a phone.
    for_phone: bool,
}

impl Window {
    pub(crate) fn is_for_phone(&self) -> bool {
        self.for_phone
    }
}

/// What the end that was asked hears of an attempt.
enum Event {
    /// A computer tried and was turned away before any code.
    TurnedAway(String),
    /// Both ends have a code: the user says whether it is the same.
    Code {
        code: Code,
        from: String,
        answer: oneshot::Sender<bool>,
        outcome: oneshot::Receiver<Result<Paired, String>>,
    },
}

/// What came of a pairing that both users agreed to.
pub(crate) struct Paired {
    /// What the other computer is called here.
    name: String,
    /// Whether the other said that it kept this one.
    confirmed: bool,
}

/// Why nothing came of a pairing.
pub(crate) struct NotPaired {
    why: String,
    /// What the user can do about it, when there is something.
    help: Option<String>,
}

impl From<String> for NotPaired {
    fn from(why: String) -> Self {
        Self { why, help: None }
    }
}

impl From<&str> for NotPaired {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

/// Something the other end said, or the user typed, shown as it is only
/// when it holds nothing that a terminal would take for a command.
fn printable(text: &str) -> String {
    let shown: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
    if shown.is_empty() {
        "no reason".to_owned()
    } else {
        shown
    }
}

/// The name another computer offers, if it can name one here.
fn offered_name(message: &Value) -> String {
    text(message, "name")
        .filter(|name| is_computer_name(name))
        .unwrap_or("computer")
        .to_owned()
}

pub(crate) fn addresses(message: &Value) -> Vec<SocketAddr> {
    message
        .get("addresses")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|address| address.as_str()?.parse().ok())
        .take(16)
        .collect()
}

fn bytes<const N: usize>(message: &Value, field: &str) -> Option<[u8; N]> {
    code::unhex(text(message, field)?)?.try_into().ok()
}

/// What an end tells of itself for the other to find it: where it accepts,
/// and its relays when it uses some (ADR 0068), which an earlier version does
/// not read.
struct Found {
    addresses: Vec<SocketAddr>,
    relays: Vec<RelayUrl>,
    phone: bool,
}

impl Found {
    fn of(message: &Value) -> Self {
        Self {
            addresses: addresses(message),
            relays: relays_said(message),
            phone: message.get("phone").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// The stream two ends pair on.
pub(crate) struct Peer {
    send: SendStream,
    recv: BufReader<RecvStream>,
    connection: Connection,
    /// What the other one was reached from: a connection ends with its
    /// endpoint, and the one a phone is paired from can be for that alone.
    from: Option<Endpoint>,
}

impl Peer {
    pub(crate) fn new(send: SendStream, recv: RecvStream, connection: Connection) -> Self {
        Self {
            send,
            recv: BufReader::new(recv),
            connection,
            from: None,
        }
    }

    /// The key of the other end, from the handshake.
    pub(crate) fn key(&self) -> PublicKey {
        self.connection.remote_id()
    }

    pub(crate) async fn say(&mut self, message: &Value) -> Result<(), String> {
        match lines::write(&mut self.send, message).await {
            Ok(()) => Ok(()),
            Err(_) => Err(self.lost()),
        }
    }

    pub(crate) async fn hear(&mut self) -> Result<Value, String> {
        match lines::read(&mut self.recv).await {
            Ok(Some(message)) => Ok(message),
            _ => Err(self.lost()),
        }
    }

    fn lost(&self) -> String {
        match self.connection.close_reason() {
            Some(reason) => crate::link::refused("the other computer", &reason),
            None => "the other computer hung up".to_owned(),
        }
    }

    /// Ends the connection once the other end has said all it had to say.
    /// What is sent but not yet read there is dropped when the connection
    /// closes, a "no" included: each end finishes what it says only once it
    /// has heard what it needs, so its end of the stream comes after that.
    /// The wait covers a few packets sent again on a computer that is busy.
    pub(crate) async fn end(mut self) {
        let _ = self.send.finish();
        let drained = async {
            let mut buffer = [0; 1024];
            while matches!(self.recv.read(&mut buffer).await, Ok(1..)) {}
        };
        let _ = tokio::time::timeout(KEPT_PATIENCE, drained).await;
        self.connection.close(close_code(close::DONE), b"done");
        // Told to the other end before the endpoint goes, if it goes.
        drop(self.from.take());
    }
}

/// Each end says yes or no; both must say yes.
async fn agree(peer: &mut Peer, user: impl Future<Output = bool>) -> Result<(), String> {
    let Peer {
        send,
        recv,
        connection,
        from: _,
    } = peer;
    let theirs = lines::read(recv);
    tokio::pin!(theirs);
    tokio::pin!(user);
    let (mut mine, mut their) = (None, None);
    loop {
        match (mine, their) {
            (Some(false), _) => return Err("it was refused here".to_owned()),
            (_, Some(false)) => return Err("it was refused on the other computer".to_owned()),
            (Some(true), Some(true)) => return Ok(()),
            _ => {}
        }
        tokio::select! {
            yes = &mut user, if mine.is_none() => {
                mine = Some(yes);
                if lines::write(send, &json!({"answer": yes})).await.is_err() && yes {
                    return Err(lost(connection));
                }
            }
            said = &mut theirs, if their.is_none() => {
                let said = said.ok().flatten().ok_or_else(|| lost(connection))?;
                their = Some(said.get("answer").and_then(Value::as_bool).unwrap_or(false));
            }
        }
    }
}

fn lost(connection: &Connection) -> String {
    match connection.close_reason() {
        Some(reason) => crate::link::refused("the other computer", &reason),
        None => "the other computer hung up".to_owned(),
    }
}

/// Keeps the other computer in the book, then says so and waits to hear
/// the same.
async fn keep(
    link: &Arc<Link>,
    peer: &mut Peer,
    offered: String,
    wanted: Option<String>,
    found: Found,
) -> Result<Paired, String> {
    let key = peer.connection.remote_id();
    let files = link.files.clone();
    let (is_phone, here_is_phone) = (found.phone, link.is_phone());
    // A phone goes to the computer as soon as it keeps it, and would be
    // refused there as long as it is not kept itself: the computer is first.
    let mut confirmed = here_is_phone && says_kept(peer).await;
    let name = tokio::task::spawn_blocking(move || {
        files.change(|book| {
            let name = keep_in(book, key, &offered, wanted, found);
            if here_is_phone {
                book.follow_relays_of_computers();
            }
            Ok(name)
        })
    })
    .await
    .map_err(|error| error.to_string())??;
    // It is not told again that it is near as long as nothing of it changes.
    let near = crate::link::lock(&link.pairable).get(&key).cloned();
    if let Some(near) = near {
        crate::link::lock(&link.nearby).insert(key, near.addresses);
    }
    link.reload();
    // What it said when it refused this one is over.
    link.is_let_in_by(&key);
    if !is_phone {
        link.wait_until_reachable(&name).await;
    }
    log::info!("paired with {name}");
    if !here_is_phone {
        let _ = tokio::task::spawn_blocking(crate::autostart::add).await;
    }
    peer.say(&json!({"kept": true})).await?;
    if !here_is_phone {
        confirmed = says_kept(peer).await;
    }
    Ok(Paired { name, confirmed })
}

/// Waits for the other end to say that it kept this one.
async fn says_kept(peer: &mut Peer) -> bool {
    matches!(
        tokio::time::timeout(KEPT_PATIENCE, peer.hear()).await,
        Ok(Ok(message)) if message.get("kept").and_then(Value::as_bool) == Some(true)
    )
}

/// Puts the other end in the book, and returns what it is called there.
fn keep_in(
    book: &mut Book,
    key: PublicKey,
    offered: &str,
    wanted: Option<String>,
    found: Found,
) -> String {
    if let Some(known) = book.computers.iter_mut().find(|c| c.key == key) {
        // Paired again: it keeps the name it had.
        known.addresses = found.addresses;
        known.relays = found.relays;
        known.phone = found.phone;
        known.paired = now();
        // Paired again on purpose: it is let in again.
        known.disconnected = false;
        return known.name.clone();
    }
    let name = book.free_name(wanted.as_deref().unwrap_or(offered));
    book.computers.push(Computer {
        name: name.clone(),
        key,
        paired: now(),
        connected: now(),
        addresses: found.addresses,
        disconnected: false,
        relays: found.relays,
        phone: found.phone,
    });
    name
}

/// Closes the window, and lets the endpoint be bound again, whatever ends
/// the pairing.
struct Closing<'a>(&'a Link);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.announce(None);
        *crate::link::lock(&self.0.window) = None;
        self.0.pairing_open.send_replace(false);
        self.0.pairing_busy.send_replace(false);
        self.0.bump();
    }
}

/// What the user of this computer is told, as lines of JSON.
async fn tell<W: AsyncWrite + Unpin>(user: &mut W, message: Value) {
    let _ = lines::write(user, &message).await;
}

/// Whether the user said yes; no when they left.
async fn user_says<R: AsyncBufRead + Unpin>(user: &mut R) -> bool {
    matches!(
        lines::read(user).await,
        Ok(Some(message)) if message.get("answer").and_then(Value::as_bool) == Some(true)
    )
}

/// Pairing asked for on this computer: shows the line, waits for another
/// computer, and asks the user to compare the codes. With `for_phone`, the
/// line is for a phone to read as a code.
pub(crate) async fn ask<R, W>(
    link: Arc<Link>,
    from_user: R,
    mut to_user: W,
    name: Option<String>,
    for_phone: bool,
) where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    // The pairing is over here before its user is told: they may ask for
    // another one at once, and are not to hear that there is one already.
    let outcome = ask_once(&link, from_user, &mut to_user, name, for_phone).await;
    if let Some(outcome) = outcome {
        say_outcome(&mut to_user, outcome, None).await;
    }
}

/// The same, up to what the user is to be told of how it ended; nothing when
/// they left.
async fn ask_once<R, W>(
    link: &Arc<Link>,
    mut from_user: R,
    to_user: &mut W,
    name: Option<String>,
    for_phone: bool,
) -> Option<Result<Paired, NotPaired>>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (events, mut attempts) = mpsc::channel(4);
    let deadline = Instant::now() + patience();
    let opened = (|| {
        let mut window = crate::link::lock(&link.window);
        if window.is_some() || *link.pairing_busy.borrow() {
            return Err("this computer is already being paired".to_owned());
        }
        *window = Some(Window {
            secret: code::secret()?,
            deadline,
            events: Some(events),
            name,
            for_phone,
        });
        Ok(())
    })();
    if let Err(why) = opened {
        tell(to_user, json!({ "ended": why })).await;
        return None;
    }
    let closing = Closing(link);
    link.pairing_open.send_replace(true);
    link.bump();
    let endpoint = match link.accepting_endpoint().await {
        Ok(endpoint) => endpoint,
        Err(why) => {
            drop(closing);
            tell(to_user, json!({ "ended": why })).await;
            return None;
        }
    };
    let secret = crate::link::lock(&link.window).as_ref().map(|w| w.secret)?;
    let line = Line {
        key: link.public(),
        addresses: link.accepting_addresses(&endpoint),
        relays: if for_phone {
            link.relay_to_be_found_at().await.into_iter().collect()
        } else {
            Vec::new()
        },
        secret,
    };
    // Those on the local network see it in their list (ADR 0062). Not the
    // one for a phone: who has its secret is taken for who read the code.
    if !for_phone {
        link.announce(Some(crate::nearby::waiting_to_be_paired(
            &secret,
            &link.host_name,
        )));
    }
    tell(
        to_user,
        json!({"line": line.to_string(), "name": link.host_name, "seconds": patience().as_secs()}),
    )
    .await;

    // The user says nothing before the code: what they say first is the
    // answer, or that they left.
    let answer = user_says(&mut from_user);
    tokio::pin!(answer);
    let (code, from, reply, outcome) = tokio::select! {
        event = attempts.recv() => match event {
            Some(Event::TurnedAway(why)) => return Some(Err(why.into())),
            Some(Event::Code { code, from, answer, outcome }) => (code, from, answer, outcome),
            None => return None,
        },
        () = tokio::time::sleep_until(deadline) => {
            return Some(Err("the two minutes passed".into()));
        }
        _ = &mut answer => return None,
    };
    tell(to_user, json!({"code": code.to_string(), "from": from})).await;
    let mut outcome = outcome;
    let ended = tokio::select! {
        yes = &mut answer => {
            let _ = reply.send(yes);
            outcome.await
        }
        ended = &mut outcome => ended,
    };
    let ended = ended.unwrap_or_else(|_| Err("pairing ended".to_owned()));
    Some(ended.map_err(NotPaired::from))
}

/// Tells what came of a pairing, and of which request when it is one that
/// came to the page.
pub(crate) async fn say_outcome<W: AsyncWrite + Unpin>(
    to_user: &mut W,
    outcome: Result<Paired, NotPaired>,
    request: Option<u64>,
) {
    let mut message = match outcome {
        Ok(Paired { name, confirmed }) => json!({"paired": name, "confirmed": confirmed}),
        Err(NotPaired { why, help }) => {
            json!({"ended": format!("{why}, and nothing was kept"), "help": help})
        }
    };
    message["request"] = json!(request);
    tell(to_user, message).await;
}

/// The end that was asked gives its number, hears the one of the other and
/// checks that it is the one that end committed to: the code both show.
async fn exchange(link: &Arc<Link>, peer: &mut Peer, hello: &Value) -> Result<Code, String> {
    let commitment = bytes::<32>(hello, "commit").ok_or("the other computer said no number")?;
    let nonce: Nonce = code::nonce()?;
    let endpoint = link.endpoint().await?;
    let ours = link.accepting_addresses(&endpoint);
    peer.say(&json!({
        "name": link.host_name,
        "nonce": code::hex(&nonce),
        "addresses": ours.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "relays": link.whereabouts(),
    }))
    .await?;
    let said = tokio::time::timeout(NUMBER_PATIENCE, peer.hear())
        .await
        .map_err(|_| "the other computer said no number")??;
    let theirs: Nonce = bytes(&said, "nonce").ok_or("the other computer said no number")?;
    if code::commitment(&theirs) != commitment {
        let why = "the other computer did not keep to the number it gave: someone may \
                   be between the two computers";
        let _ = peer.say(&json!({ "refused": why })).await;
        return Err(why.to_owned());
    }
    Ok(code::digits(&link.public(), &peer.key(), &nonce, &theirs))
}

/// The end that was asked without a line, once the other said `hello`: shows
/// the code, and keeps the other computer once both users said yes.
pub(crate) async fn as_asked<W: AsyncWrite + Unpin>(
    link: &Arc<Link>,
    peer: &mut Peer,
    hello: &Value,
    wanted: Option<String>,
    user: impl Future<Output = bool>,
    to_user: &mut W,
    request: Option<u64>,
) -> Result<Paired, String> {
    let code = exchange(link, peer, hello).await?;
    let from = offered_name(hello);
    let shown = json!({"code": code.to_string(), "from": from, "request": request});
    tell(to_user, shown).await;
    agree(peer, user).await?;
    keep(link, peer, from, wanted, Found::of(hello)).await
}

/// Another computer that comes to be paired with this one, which asked for
/// it.
pub(crate) async fn asked(link: Arc<Link>, connection: Connection, relayed: bool) {
    let window = crate::link::lock(&link.window).as_ref().map(|window| {
        (
            window.secret,
            window.deadline,
            window.events.clone(),
            window.name.clone(),
        )
    });
    let Some((secret, deadline, Some(events), wanted)) = window else {
        connection.close(close_code(close::NOT_PAIRING), b"not pairing");
        return;
    };
    let Ok((send, recv)) = connection.accept_bi().await else {
        return;
    };
    let mut peer = Peer::new(send, recv, connection);
    let hello = match tokio::time::timeout_at(deadline, peer.hear()).await {
        Ok(Ok(hello)) => hello,
        _ => return,
    };
    let with_secret = bytes::<16>(&hello, "secret");
    let has_it = with_secret.is_some_and(|theirs| code::same_secret(&theirs, &secret));
    if !has_it && relayed {
        // Anyone who knows the key of this computer can come through a
        // relay, and would end every pairing: the phone that is waited for
        // is still. The secret is not to be guessed in two minutes.
        peer.connection
            .close(close_code(close::NOT_PAIRING), b"not pairing");
        return;
    }
    if !has_it {
        // A line that is wrong ends the pairing: whoever has the right one
        // can ask for another, and nobody gets a second try at guessing.
        let taken = crate::link::lock(&link.window)
            .as_mut()
            .and_then(|window| window.events.take());
        let _ = peer
            .say(
                &json!({"refused": "the line is not the one the other computer shows: \
                                    its two minutes may have passed"}),
            )
            .await;
        peer.end().await;
        // Told only now, as the outcome at the end of this function is.
        if let Some(events) = taken {
            let _ = events.try_send(Event::TurnedAway(
                "a computer came with a line that is not the one shown here".to_owned(),
            ));
        }
        return;
    }
    if bytes::<32>(&hello, "commit").is_none() {
        return peer.end().await;
    }
    // From here on this attempt is the one: no other is let in. The endpoint
    // is kept for it while the window is there: whoever closes it after this
    // lets go of the endpoint too.
    let taken = {
        let mut window = crate::link::lock(&link.window);
        let taken = window.as_mut().and_then(|window| window.events.take());
        if taken.is_some() {
            link.pairing_busy.send_replace(true);
        }
        taken
    };
    if taken.is_none() {
        let _ = peer
            .say(&json!({"refused": "the other computer is already being paired"}))
            .await;
        return peer.end().await;
    }
    let (answer, answered) = oneshot::channel();
    let (outcome, told) = oneshot::channel();
    let result = tokio::time::timeout_at(deadline, async {
        let code = exchange(&link, &mut peer, &hello).await?;
        events
            .send(Event::Code {
                code,
                from: offered_name(&hello),
                answer,
                outcome: told,
            })
            .await
            .map_err(|_| "the user left".to_owned())?;
        agree(&mut peer, async { answered.await.unwrap_or(false) }).await?;
        keep(
            &link,
            &mut peer,
            offered_name(&hello),
            wanted,
            Found::of(&hello),
        )
        .await
    })
    .await
    .unwrap_or_else(|_| Err("the two minutes passed".to_owned()));
    // The user is told only once the other end has heard all. Telling them
    // ends the pairing here, and an endpoint that accepted only for it is
    // then closed, the connection with it: what it had not sent yet would
    // be dropped, a "no" included.
    peer.end().await;
    let _ = outcome.send(result);
}

/// Why the computer of `key` does not answer, as far as can be told from
/// here.
fn silent(link: &Link, key: &PublicKey) -> NotPaired {
    let Some(port) = nearby::heard_port(link, key) else {
        return "the other computer does not answer: it may be on another network, or its \
                firewall may let nothing in"
            .into();
    };
    let name = crate::link::lock(&link.pairable)
        .get(key)
        .map_or_else(|| "the other computer".to_owned(), |near| near.name.clone());
    NotPaired {
        why: nearby::behind_a_firewall(&name, port),
        help: Some(format!(
            "{}. Pairing may also work the other way round, asked from {name}",
            nearby::opening(port)
        )),
    }
}

/// Connects to the computer of `key` to pair with it, and says who this one
/// is, with the secret of the line if there is one: the stream, what the
/// other answered, and the number of this end.
async fn reach(
    link: &Arc<Link>,
    key: PublicKey,
    addresses: Vec<SocketAddr>,
    relays: Vec<RelayUrl>,
    secret: Option<&Secret>,
) -> Result<(Peer, Value, Nonce), NotPaired> {
    let endpoint = link.endpoint_to_pair(!relays.is_empty()).await?;
    let addresses = addresses.into_iter().map(TransportAddr::Ip);
    let relays = relays.into_iter().map(TransportAddr::Relay);
    let target = EndpointAddr::from_parts(key, addresses.chain(relays));
    let protocol = if secret.is_some() {
        PAIR_ALPN
    } else {
        PAGE_ALPN
    };
    let connecting = endpoint.connect(target, protocol);
    let connection = match tokio::time::timeout(REACH_PATIENCE, connecting).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => {
            return Err(format!("the other computer cannot be reached: {error}").into());
        }
        Err(_) => return Err(silent(link, &key)),
    };
    let (send, recv) = connection.open_bi().await.map_err(|_| lost(&connection))?;
    let mut peer = Peer::new(send, recv, connection);
    peer.from = Some(endpoint.clone());
    let nonce: Nonce = code::nonce()?;
    let ours = link.accepting_addresses(&endpoint);
    let mut hello = json!({
        "name": link.host_name,
        "commit": code::hex(&code::commitment(&nonce)),
        "addresses": ours.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "relays": link.whereabouts(),
    });
    if let Some(secret) = secret {
        hello["secret"] = json!(code::hex(secret));
    }
    if link.is_phone() {
        hello["phone"] = json!(true);
    }
    peer.say(&hello).await?;
    let answer = tokio::time::timeout(NUMBER_PATIENCE, peer.hear())
        .await
        .map_err(|_| "the other computer said no number")??;
    if let Some(why) = text(&answer, "refused") {
        return Err(printable(why).into());
    }
    Ok((peer, answer, nonce))
}

/// The end that asked, once the other answered: shows the code, and keeps
/// the other computer, reached at `known` if it says no better, once both
/// users said yes.
async fn as_joining<W: AsyncWrite + Unpin>(
    link: &Arc<Link>,
    (mut peer, answer, nonce): (Peer, Value, Nonce),
    known: Vec<SocketAddr>,
    wanted: Option<String>,
    user: impl Future<Output = bool>,
    to_user: &mut W,
) -> Result<Paired, NotPaired> {
    let theirs: Nonce = bytes(&answer, "nonce").ok_or("the other computer said no number")?;
    peer.say(&json!({"nonce": code::hex(&nonce)})).await?;
    let code = code::digits(&peer.key(), &link.public(), &theirs, &nonce);
    let from = offered_name(&answer);
    tell(to_user, json!({"code": code.to_string(), "from": from})).await;
    let kept = async {
        agree(&mut peer, user).await?;
        let mut found = Found::of(&answer);
        if found.addresses.is_empty() {
            found.addresses = known;
        }
        // Where it was reached is known to work from here, whatever it says
        // of itself.
        if let Some(address) = crate::link::address_of(&peer.connection) {
            found.addresses.retain(|told| *told != address);
            found.addresses.insert(0, address);
        }
        keep(link, &mut peer, from, wanted, found).await
    }
    .await;
    peer.end().await;
    kept.map_err(NotPaired::from)
}

/// Pairing this computer with the one that shows `line`.
pub(crate) async fn join<R, W>(
    link: Arc<Link>,
    mut from_user: R,
    mut to_user: W,
    line: Line,
    name: Option<String>,
) where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let Some(turn) = Turn::take(&link) else {
        return already(&mut to_user).await;
    };
    let deadline = Instant::now() + patience();
    let outcome = tokio::time::timeout_at(deadline, async {
        if line.key == link.public() {
            return Err(NotPaired::from("this is the line of this computer itself"));
        }
        let known = line.addresses.clone();
        let (relays, secret) = (line.relays, Some(&line.secret));
        let reached = reach(&link, line.key, known.clone(), relays, secret).await?;
        // The code that a phone read is of the computer it reached, whose
        // user says yes there.
        let has_read_it = link.is_phone();
        let user = async { has_read_it || user_says(&mut from_user).await };
        as_joining(&link, reached, known, name, user, &mut to_user).await
    })
    .await
    .unwrap_or_else(|_| Err("the two minutes passed".into()));
    // Before the user is told, as in `ask`.
    drop(turn);
    say_outcome(&mut to_user, outcome, None).await;
}

async fn already<W: AsyncWrite + Unpin>(to_user: &mut W) {
    tell(
        to_user,
        json!({"ended": "this computer is already being paired"}),
    )
    .await;
}

/// This computer no longer asks another one.
struct Asked<'a>(&'a Link);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        *crate::link::lock(&self.0.asking) = None;
    }
}

/// Asks the computer of `key`, whose page "Computers" is shown, to pair with
/// this one (ADR 0067). It is reached where it is heard on the local
/// network, and at `addresses`.
///
/// When that one asks this one at the same time, as when the firewall of one
/// lets nothing in and the user then clicks there, the two requests are one:
/// the one that gets through, or that of the lower key when both do.
pub(crate) async fn request<R, W>(
    link: Arc<Link>,
    from_user: R,
    mut to_user: W,
    key: PublicKey,
    mut addresses: Vec<SocketAddr>,
    name: Option<String>,
) where
    R: AsyncBufRead + Send + Unpin + 'static,
    W: AsyncWrite + Unpin,
{
    let Some(turn) = Turn::take(&link) else {
        return already(&mut to_user).await;
    };
    if key == link.public() {
        drop(turn);
        let ended = json!({"ended": "this is this computer itself"});
        return tell(&mut to_user, ended).await;
    }
    if let Some(near) = crate::link::lock(&link.pairable).get(&key) {
        addresses.extend(&near.addresses);
    }
    if addresses.is_empty() {
        drop(turn);
        let ended = "the other computer is no longer seen on this network";
        return tell(&mut to_user, json!({ "ended": ended })).await;
    }
    let deadline = Instant::now() + patience();
    let mut said = hear_user(from_user);
    let (sender, mut theirs) = mpsc::channel(1);
    *crate::link::lock(&link.asking) = Some((key, sender));
    let asking = Asked(&link);
    let met = {
        let ours = reach(&link, key, addresses.clone(), Vec::new(), None);
        tokio::pin!(ours);
        tokio::select! {
            reached = &mut ours => reached.map(Met::Ours),
            Some((peer, hello)) = theirs.recv() => {
                let first = link.public() < key;
                let ours = async { if first { ours.await.ok() } else { None } };
                match tokio::time::timeout(BOTH_PATIENCE, ours).await {
                    Ok(Some(reached)) => Ok(Met::Ours(reached)),
                    _ => Ok(Met::Theirs(peer, hello)),
                }
            }
            // The user left before any code: they are the one who closed it.
            _ = said.recv() => return,
        }
    };
    drop(asking);
    let user = async {
        let said = said.recv().await;
        said.is_some_and(|said| said.get("answer").and_then(Value::as_bool) == Some(true))
    };
    let outcome = tokio::time::timeout_at(deadline, async {
        match met? {
            Met::Ours(reached) => {
                as_joining(&link, reached, addresses, name, user, &mut to_user).await
            }
            Met::Theirs(mut peer, hello) => {
                let kept = as_asked(&link, &mut peer, &hello, name, user, &mut to_user, None).await;
                peer.end().await;
                kept.map_err(NotPaired::from)
            }
        }
    })
    .await
    .unwrap_or_else(|_| Err("the two minutes passed".into()));
    drop(turn);
    say_outcome(&mut to_user, outcome, None).await;
}

/// How two computers that pair without a line met.
enum Met {
    /// The other one answered the request of this one.
    Ours((Peer, Value, Nonce)),
    /// It asked at the same time, and its request is the one that goes on.
    Theirs(Peer, Value),
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use gypaete_proto::local::RuntimeDir;

    use super::*;
    use crate::bridge::Daemon;
    use crate::link::Kind;

    /// A user who looks, as they are told something, whether another pairing
    /// could begin.
    struct Looks {
        link: Arc<Link>,
        said: String,
        could_begin: bool,
    }

    impl AsyncWrite for Looks {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.could_begin =
                !*self.link.pairing_busy.borrow() && crate::link::lock(&self.link.window).is_none();
            self.said.push_str(&String::from_utf8_lossy(bytes));
            Poll::Ready(Ok(bytes.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    impl Looks {
        fn is_told(&self, what: &str) {
            assert!(self.said.contains(what), "{}", self.said);
            assert!(self.could_begin, "too early: {}", self.said);
        }
    }

    /// A link that is bound to nothing: no pairing of it goes far.
    fn link() -> Arc<Link> {
        let nowhere = PathBuf::from("/nonexistent/gypaete-link-pairing");
        let runtime = RuntimeDir::new(&nowhere);
        let daemon = Daemon {
            directory: runtime.clone(),
            program: PathBuf::new(),
            appeared: tokio::sync::watch::Sender::new(()),
        };
        Link::new(
            runtime,
            crate::book::Files::new(nowhere),
            iroh::SecretKey::from_bytes(&[7; 32]),
            "desk".to_owned(),
            daemon,
            Kind::Computer,
        )
    }

    #[tokio::test(start_paused = true)]
    async fn a_pairing_is_over_before_the_user_is_told() {
        let link = link();
        let user = || Looks {
            link: Arc::clone(&link),
            said: String::new(),
            could_begin: false,
        };
        // The user stays, and says nothing.
        let (_stays, silent) = tokio::io::duplex(64);

        let mut asked = user();
        ask(
            Arc::clone(&link),
            BufReader::new(silent),
            &mut asked,
            None,
            false,
        )
        .await;
        asked.is_told("does not accept");

        let line = Line {
            key: link.public(),
            addresses: Vec::new(),
            relays: Vec::new(),
            secret: code::secret().expect("a secret"),
        };
        let mut joining = user();
        join(
            Arc::clone(&link),
            tokio::io::empty(),
            &mut joining,
            line,
            None,
        )
        .await;
        joining.is_told("this computer itself");

        let mut clicked = user();
        let (key, itself) = (link.public(), Vec::new());
        request(
            Arc::clone(&link),
            tokio::io::empty(),
            &mut clicked,
            key,
            itself,
            None,
        )
        .await;
        clicked.is_told("this computer itself");
    }
}
