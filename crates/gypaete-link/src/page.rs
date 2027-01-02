//! The page "Computers" of this computer while a window shows it (ADR 0067):
//! the computers of the local network then see this one, and one of them can
//! ask it to pair, without a line of text and with nothing asked for here
//! first.
//!
//! What a stranger can do with it is bounded here: one request at a time, a
//! computer that was refused is not heard again, and after a few requests
//! that ended without a yes none is, until the page is opened again. The
//! gate of the endpoint turns the others away, before they say anything.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use iroh::PublicKey;
use iroh::endpoint::Connection;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::lines;
use crate::link::{Link, close, code as close_code, lock};
use crate::pairing::{self, NotPaired, Peer};

/// How many requests may end without a yes each time the page is opened.
const MOST_WITHOUT_YES: u32 = 3;

/// How long a computer that connects is given to say what it wants.
const HELLO_PATIENCE: Duration = Duration::from_secs(10);

/// The pages that are shown, and what came of the requests since one was
/// last opened.
#[derive(Debug, Default)]
pub(crate) struct Pages {
    shown: Vec<(u64, mpsc::Sender<Request>)>,
    opened: u64,
    refused: HashSet<PublicKey>,
    without_yes: u32,
}

impl Pages {
    /// Whether a page is shown and still takes requests.
    pub(crate) fn listen(&self) -> bool {
        !self.shown.is_empty() && !self.are_spent()
    }

    /// Whether no page is shown.
    pub(crate) fn are_left(&self) -> bool {
        self.shown.is_empty()
    }

    /// Whether too many requests ended without a yes.
    pub(crate) fn are_spent(&self) -> bool {
        self.without_yes >= MOST_WITHOUT_YES
    }

    /// Whether the computer of `key` may ask.
    pub(crate) fn hear(&self, key: &PublicKey) -> bool {
        self.listen() && !self.refused.contains(key)
    }

    fn open(&mut self, requests: mpsc::Sender<Request>) -> u64 {
        self.opened += 1;
        self.refused.clear();
        self.without_yes = 0;
        self.shown.push((self.opened, requests));
        self.opened
    }

    fn leave(&mut self, number: u64) {
        self.shown.retain(|(shown, _)| *shown != number);
    }

    fn ended_without_yes(&mut self, key: PublicKey, refused: bool) {
        self.without_yes += 1;
        if refused {
            self.refused.insert(key);
        }
    }
}

/// Another computer that asks to be paired, and its turn.
pub(crate) struct Request {
    peer: Peer,
    hello: Value,
    turn: Turn,
}

/// The turn of one pairing: no other starts before it is dropped, and the
/// endpoint is not bound again meanwhile.
pub(crate) struct Turn(Arc<Link>);

impl Turn {
    pub(crate) fn take(link: &Arc<Link>) -> Option<Self> {
        if lock(&link.window).is_some() || link.pairing_busy.send_replace(true) {
            return None;
        }
        Some(Self(Arc::clone(link)))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.pairing_busy.send_replace(false);
        self.0.bump();
    }
}

/// The page is no longer shown, however that came.
struct Leaving<'a>(&'a Link, u64);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.0.pages.send_modify(|pages| pages.leave(self.1));
        self.0.pages_changed();
    }
}

/// What a user says, a message at a time. Read apart: nothing is lost when
/// whoever waits for it stops waiting. It ends when the user leaves.
pub(crate) fn hear_user<R>(mut from_user: R) -> mpsc::Receiver<Value>
where
    R: AsyncBufRead + Send + Unpin + 'static,
{
    let (sender, said) = mpsc::channel(4);
    tokio::spawn(async move {
        while let Ok(Some(message)) = lines::read(&mut from_user).await {
            if sender.send(message).await.is_err() {
                return;
            }
        }
    });
    said
}

/// A window shows the page, until it hangs up. It is told of each request
/// under a number, and answers with it: an answer that comes late is never
/// taken for one to the next request.
pub(crate) async fn show<R, W>(link: Arc<Link>, from_user: R, mut to_user: W)
where
    R: AsyncBufRead + Send + Unpin + 'static,
    W: AsyncWrite + Unpin,
{
    let (sender, mut requests) = mpsc::channel(1);
    let mut page = 0;
    link.pages.send_modify(|pages| page = pages.open(sender));
    let _leaving = Leaving(&link, page);
    link.pages_changed();
    let mut said = hear_user(from_user);
    let mut number = 0;
    loop {
        tokio::select! {
            message = said.recv() => if message.is_none() { return },
            Some(request) = requests.recv() => {
                number += 1;
                answer(&link, request, number, &mut said, &mut to_user).await;
            }
        }
    }
}

async fn answer<W: AsyncWrite + Unpin>(
    link: &Arc<Link>,
    request: Request,
    number: u64,
    said: &mut mpsc::Receiver<Value>,
    to_user: &mut W,
) {
    let Request {
        mut peer,
        hello,
        turn,
    } = request;
    let key = peer.key();
    let deadline = Instant::now() + pairing::patience();
    let mut here = None;
    let user = async {
        let yes = loop {
            let Some(message) = said.recv().await else {
                break false;
            };
            if message.get("request").and_then(Value::as_u64) == Some(number) {
                break message.get("answer").and_then(Value::as_bool) == Some(true);
            }
        };
        here = Some(yes);
        yes
    };
    let asked = pairing::as_asked(
        link,
        &mut peer,
        &hello,
        None,
        user,
        &mut *to_user,
        Some(number),
    );
    let outcome = tokio::time::timeout_at(deadline, asked)
        .await
        .unwrap_or_else(|_| Err("the two minutes passed".to_owned()));
    if here != Some(true) {
        link.pages
            .send_modify(|pages| pages.ended_without_yes(key, here == Some(false)));
        link.pages_changed();
    }
    peer.end().await;
    // The turn is given back before the user is told that it is over: another
    // computer may ask from then on, and is not to hear that this one is busy.
    drop(turn);
    pairing::say_outcome(to_user, outcome.map_err(NotPaired::from), Some(number)).await;
}

/// Another computer that asks to be paired, let through by the gate.
pub(crate) async fn asked(link: Arc<Link>, connection: Connection) {
    let key = connection.remote_id();
    let opened = tokio::time::timeout(HELLO_PATIENCE, async {
        let (send, recv) = connection.accept_bi().await.ok()?;
        let mut peer = Peer::new(send, recv, connection.clone());
        let hello = peer.hear().await.ok()?;
        Some((peer, hello))
    });
    let Ok(Some((mut peer, hello))) = opened.await else {
        connection.close(close_code(close::NOT_SHOWN), b"nothing was asked");
        return;
    };
    // This computer is asking that one: the two requests are one.
    let asking = lock(&link.asking)
        .as_ref()
        .filter(|(asked, _)| *asked == key)
        .map(|(_, theirs)| theirs.clone());
    if let Some(theirs) = asking {
        let _ = theirs.try_send((peer, hello));
        return;
    }
    let Some(turn) = Turn::take(&link) else {
        let busy = "the other computer is being paired already: try again in a moment";
        let _ = peer.say(&json!({ "refused": busy })).await;
        return peer.end().await;
    };
    // The page may have been left, or this computer refused, since the gate.
    let page = {
        let pages = link.pages.borrow();
        let last = pages.shown.last().filter(|_| pages.hear(&key));
        last.map(|(_, requests)| requests.clone())
    };
    let request = Request { peer, hello, turn };
    let sent = match page {
        Some(page) if link.is_open() => page.try_send(request).is_ok(),
        _ => false,
    };
    if !sent {
        connection.close(close_code(close::NOT_SHOWN), b"not shown");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> PublicKey {
        iroh::SecretKey::from_bytes(&[seed; 32]).public()
    }

    #[test]
    fn requests_are_heard_while_a_page_is_shown_and_a_few_only() {
        let (sender, _requests) = mpsc::channel(1);
        let mut pages = Pages::default();
        assert!(!pages.hear(&key(1)), "no page is shown");
        let first = pages.open(sender.clone());
        assert!(pages.hear(&key(1)));

        pages.ended_without_yes(key(1), true);
        assert!(!pages.hear(&key(1)), "it was refused");
        assert!(pages.hear(&key(2)), "another was not");
        pages.ended_without_yes(key(2), false);
        assert!(pages.hear(&key(2)), "nobody answered it: it may ask again");
        pages.ended_without_yes(key(3), true);
        assert!(pages.are_spent());
        assert!(!pages.hear(&key(4)), "whoever asks, with whatever key");

        // Opened again, in another window here.
        let second = pages.open(sender);
        assert!(pages.hear(&key(1)));
        pages.leave(first);
        assert!(pages.hear(&key(1)), "one is still shown");
        pages.leave(second);
        assert!(!pages.hear(&key(1)));
    }
}
