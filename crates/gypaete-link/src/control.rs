//! The socket on which the link is asked to pair this computer, to say what
//! it is connected to, and to stop: `link.sock` in the runtime directory,
//! which only the user can enter.
//!
//! A request is one line of JSON with what is asked in `ask`, and the link
//! answers with lines of JSON. `watch` is answered with what the link says
//! of itself, again each time it changes, for as long as the connection is
//! open: a window learns from it whether this computer is open, and to how
//! many it is connected (ADR 0051).

use std::sync::Arc;

use gypaete_proto::local::is_computer_name;
use serde_json::{Value, json};
use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};

use crate::lines::{self, text};
use crate::link::Link;

/// What a request says it speaks; another number is refused.
pub(crate) const VERSION: u64 = 1;

pub(crate) async fn serve(link: Arc<Link>, listener: UnixListener) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        tokio::spawn(handle(Arc::clone(&link), stream));
    }
}

async fn handle(link: Arc<Link>, stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    let Ok(Some(request)) = lines::read(&mut read).await else {
        return;
    };
    if request.get("link").and_then(Value::as_u64) != Some(VERSION) {
        let _ = lines::write(
            &mut write,
            &json!({"error": "this link speaks another version: it is another build of \
                              gypaete-link, and `gypaete-link stop` lets the next one start"}),
        )
        .await;
        return;
    }
    let name = match text(&request, "name") {
        Some(name) if !is_computer_name(name) => {
            let _ = lines::write(
                &mut write,
                &json!({"error": format!("{name:?} cannot name a computer: letters, digits, \
                                          '-', '_' and '.' only")}),
            )
            .await;
            return;
        }
        name => name.map(str::to_owned),
    };
    match text(&request, "ask") {
        Some("status") => {
            let _ = lines::write(&mut write, &link.status()).await;
        }
        Some("watch") => {
            let mut changed = link.changed.subscribe();
            loop {
                changed.borrow_and_update();
                if lines::write(&mut write, &link.status()).await.is_err() {
                    return;
                }
                tokio::select! {
                    changed = changed.changed() => if changed.is_err() { return },
                    () = link.stopped() => return,
                }
            }
        }
        Some("reload") => {
            link.reload();
            let _ = lines::write(&mut write, &json!({"ok": true})).await;
        }
        Some("pair") => crate::pairing::ask(link, read, write, name).await,
        Some("join") => match text(&request, "line").map(str::parse) {
            Some(Ok(line)) => crate::pairing::join(link, read, write, line, name).await,
            Some(Err(why)) => {
                let _ = lines::write(&mut write, &json!({ "ended": why })).await;
            }
            None => {
                let _ = lines::write(&mut write, &json!({"ended": "no line was given"})).await;
            }
        },
        Some("stop") => {
            let _ = lines::write(&mut write, &json!({"ok": true})).await;
            link.stop();
        }
        _ => {
            let _ =
                lines::write(&mut write, &json!({"error": "this is not asked of a link"})).await;
        }
    }
}
