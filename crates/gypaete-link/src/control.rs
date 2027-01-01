//! The socket on which the link is asked to pair this computer, to say what
//! it is connected to, to let the others in or not, to go offline, to
//! disconnect, connect or forget one, and to stop: `link.sock` in the runtime directory,
//! which only the user can enter.
//!
//! A request is one line of JSON with what is asked in `ask`, and the link
//! answers with lines of JSON. `watch` is answered with what the link says
//! of itself, again each time it changes, for as long as the connection is
//! open: a window learns from it whether this computer is open, and to how
//! many it is connected (ADR 0051). `git` is answered with a line, then with
//! the bytes of a `git fetch` (ADR 0053).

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
        Some("git") => match (name, text(&request, "repository")) {
            (Some(name), Some(repository)) => {
                crate::git::ask(link, read, write, &name, repository).await;
            }
            _ => {
                let why = "say what to fetch, with name and repository";
                let _ = lines::write(&mut write, &json!({ "error": why })).await;
            }
        },
        Some("reload") => {
            link.reload();
            link.port_asked.notify_one();
            let _ = lines::write(&mut write, &json!({"ok": true})).await;
        }
        Some("pair" | "join" | "request") if link.book.borrow().offline => {
            let ended = "this computer is offline: it pairs once it is open or closed again";
            let _ = lines::write(&mut write, &json!({ "ended": ended })).await;
        }
        Some("pair") => {
            let for_phone = request.get("phone").and_then(Value::as_bool) == Some(true);
            crate::pairing::ask(link, read, write, name, for_phone).await;
        }
        Some("join") => match text(&request, "line").map(str::parse) {
            Some(Ok(line)) => crate::pairing::join(link, read, write, line, name).await,
            Some(Err(why)) => {
                let _ = lines::write(&mut write, &json!({ "ended": why })).await;
            }
            None => {
                let _ = lines::write(&mut write, &json!({"ended": "no line was given"})).await;
            }
        },
        // The page "Computers" of a window (ADR 0067): this computer is seen
        // for as long as the connection is open.
        Some("show") => crate::page::show(link, read, write).await,
        Some("request") => {
            let key = text(&request, "key").and_then(|key| key.parse().ok());
            match key {
                Some(key) => {
                    let addresses = crate::pairing::addresses(&request);
                    crate::pairing::request(link, read, write, key, addresses, name).await;
                }
                None => {
                    let why = "say which computer to ask, with key";
                    let _ = lines::write(&mut write, &json!({ "ended": why })).await;
                }
            }
        }
        // What the window changes (ADR 0062): what the command line writes
        // in the book itself.
        Some("accept") => {
            let answer = match request.get("on").and_then(Value::as_bool) {
                Some(on) => {
                    change(&link, move |book| {
                        book.accepting = on;
                        Ok(())
                    })
                    .await
                }
                None => json!({"error": "say whether to accept, with on"}),
            };
            let _ = lines::write(&mut write, &answer).await;
        }
        Some("offline") => {
            let answer = match request.get("on").and_then(Value::as_bool) {
                Some(on) => {
                    change(&link, move |book| {
                        book.offline = on;
                        Ok(())
                    })
                    .await
                }
                None => json!({"error": "say whether to be offline, with on"}),
            };
            let _ = lines::write(&mut write, &answer).await;
        }
        Some("anywhere") => {
            let answer = match request.get("on").and_then(Value::as_bool) {
                Some(on) => {
                    change(&link, move |book| {
                        book.anywhere = Some(on);
                        Ok(())
                    })
                    .await
                }
                None => json!({"error": "say whether to be reached from anywhere, with on"}),
            };
            let _ = lines::write(&mut write, &answer).await;
        }
        Some(asked @ ("disconnect" | "connect")) => {
            let disconnected = asked == "disconnect";
            let answer = match name {
                Some(name) => change(&link, move |book| book.disconnect(&name, disconnected)).await,
                None => json!({ "error": format!("say which computer to {asked}, with name") }),
            };
            let _ = lines::write(&mut write, &answer).await;
        }
        Some("forget") => {
            let is_phone = link.is_phone();
            let answer = match name {
                Some(name) => {
                    change(&link, move |book| {
                        let before = book.computers.len();
                        book.computers.retain(|computer| computer.name != name);
                        if book.computers.len() == before {
                            return Err(format!(
                                "no computer called {name} is paired with this one"
                            ));
                        }
                        if is_phone {
                            book.follow_relays_of_computers();
                        }
                        Ok(())
                    })
                    .await
                }
                None => json!({"error": "say which computer to forget, with name"}),
            };
            let _ = lines::write(&mut write, &answer).await;
        }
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

/// Changes the book as the command line does, and has the link do at once
/// what it says: the answer to the request.
async fn change(
    link: &Arc<Link>,
    change: impl FnOnce(&mut crate::book::Book) -> Result<(), String> + Send + 'static,
) -> Value {
    let files = link.files.clone();
    let changed = tokio::task::spawn_blocking(move || files.change(change)).await;
    match changed {
        Ok(Ok(())) => {
            link.reload();
            json!({"ok": true})
        }
        Ok(Err(why)) => json!({ "error": why }),
        Err(error) => json!({ "error": error.to_string() }),
    }
}
