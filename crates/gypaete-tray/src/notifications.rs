//! The notifications of the desktop: showing one, taking one back, and
//! being told that the user clicked on one. Nothing outside this file knows
//! of the interface of the session bus they go through (ADR 0045), which is
//! that of the [Desktop Notifications
//! Specification](https://specifications.freedesktop.org/notification-spec/latest/).
//!
//! Whoever shows notifications can take its time to answer, or never do it:
//! it is only waited for on a thread of its own.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use gypaete_client::names::{bare, computer_of};
use gypaete_client::{Client, Notice, SessionId, Subject, place_label};
use zbus::blocking::{Connection, MessageIterator, connection::Builder};
use zbus::zvariant::Value;

const INTERFACE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Who the notifications come from, as the desktop says it.
const APP_NAME: &str = "Gypaete";

/// What a click on a notification itself asks for, by the specification.
const DEFAULT_ACTION: &str = "default";

/// How long an answer of the desktop is waited for.
const ANSWER: Duration = Duration::from_secs(5);

/// How long the program waits, before it ends or is run again, for what it
/// asked the desktop to be done.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How the desktop knows a notification: the number it gave it, and who
/// that was. When the desktop shows notifications with another program, that
/// one gives the same numbers to others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    server: String,
    id: u32,
}

/// A notification that is there, or on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    session: SessionId,
    subject: Subject,
    /// `None` until the desktop has it.
    sent: Option<Sent>,
}

impl Shown {
    fn is(&self, notice: &Notice) -> bool {
        self.session == notice.session && self.subject == notice.subject
    }

    /// The notification as a line of text. `None` while the desktop does not
    /// have it: there is nothing to take back or to click on.
    pub(crate) fn to_line(&self) -> Option<String> {
        let Sent { server, id } = self.sent.as_ref()?;
        let subject = self.subject.to_words();
        Some(format!("{SHOWN} {} {subject} {server} {id}", self.session))
    }

    pub(crate) fn from_line(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        if words.next()? != SHOWN {
            return None;
        }
        Some(Self {
            session: SessionId::new(words.next()?),
            subject: Subject::from_words(&mut words)?,
            sent: Some(Sent {
                server: words.next()?.to_owned(),
                id: words.next()?.parse().ok()?,
            }),
        })
    }
}

const SHOWN: &str = "shown";

/// Where the session of a notice is, to say it: the daemon is asked what the
/// working tree is called only when there is something to tell.
pub(crate) struct Whereabouts {
    pub(crate) client: Client,
    pub(crate) repository: String,
    pub(crate) worktree: String,
}

impl Whereabouts {
    fn label(&self) -> String {
        let Self {
            client,
            repository,
            worktree,
        } = self;
        // As its daemon calls it: the notice says which computer it is of.
        let repository = bare(repository);
        if repository.is_empty() {
            return String::new();
        }
        let listed = client.list_worktrees(repository).unwrap_or_default();
        let known = listed
            .iter()
            .find(|known| known.repository == *repository && known.name == *worktree);
        place_label(repository, worktree, known)
    }
}

/// Where the session of a notice is, for the thread that shows it.
enum Place {
    /// To be asked of the daemon of this computer.
    Here(Whereabouts),
    /// What another computer answered.
    Called(String),
}

/// What is asked of the thread that speaks to the desktop, in order.
enum Order {
    Show(Notice, Place),
    Close(Sent),
    /// Everything before this is done.
    Settle(Sender<()>),
}

/// The notifications of this icon.
pub(crate) struct Notifications {
    orders: Sender<Order>,
    shown: Arc<AllShown>,
}

#[derive(Default)]
struct AllShown {
    all: Mutex<Vec<Shown>>,
    /// Held while the desktop is given one, until its number is known: a
    /// click can be heard before that, and waits for it.
    arriving: Mutex<()>,
}

impl AllShown {
    fn lock(&self) -> MutexGuard<'_, Vec<Shown>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn arriving(&self) -> MutexGuard<'_, ()> {
        self.arriving.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Notifications {
    /// Connects to the session bus. `shown` are the notifications an icon
    /// that was run in this process before left there.
    ///
    /// Calls `clicked` when the user clicks on a notification, with its
    /// session and with what the desktop gave for a window to take the
    /// focus, if anything; and `gone` when the session bus is no more, which
    /// is when the desktop session ends: an icon nobody can show any more
    /// has to leave, or it would keep the next one out.
    pub(crate) fn start(
        shown: Vec<Shown>,
        clicked: impl Fn(SessionId, Option<String>) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        let failed = |error: zbus::Error| format!("cannot reach the session bus: {error}");
        let bus = Builder::session()
            .map(|bus| bus.method_timeout(ANSWER))
            .and_then(Builder::build)
            .map_err(failed)?;
        // Everything that arrives, before anything is asked for.
        let messages = MessageIterator::from(&bus);
        let rule = format!("type='signal',sender='{INTERFACE}',interface='{INTERFACE}'");
        bus.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "AddMatch",
            &rule,
        )
        .map_err(failed)?;

        let failed = |error| format!("cannot follow the notifications: {error}");
        let shown = Arc::new(AllShown {
            all: Mutex::new(shown),
            ..AllShown::default()
        });
        let heard = Arc::clone(&shown);
        thread::Builder::new()
            .name("gypaete-tray-bus".to_owned())
            .spawn(move || {
                listen(messages, &heard, clicked);
                gone();
            })
            .map_err(failed)?;
        let (orders, asked) = mpsc::channel();
        let sending = Arc::clone(&shown);
        thread::Builder::new()
            .name("gypaete-tray-notifications".to_owned())
            .spawn(move || obey(&bus, &asked, &sending))
            .map_err(failed)?;
        Ok(Self { orders, shown })
    }

    /// Shows a notification. What was said of the status of its session
    /// before is over, and taken back.
    pub(crate) fn show(&self, notice: Notice, place: Whereabouts) {
        if matches!(notice.subject, Subject::Status(_)) {
            self.keep(&notice.session, |subject| {
                !matches!(subject, Subject::Status(_))
            });
        }
        self.shown.lock().push(Shown {
            session: notice.session.clone(),
            subject: notice.subject.clone(),
            sent: None,
        });
        if computer_of(notice.session.as_str()).is_none() {
            self.order(Order::Show(notice, Place::Here(place)));
            return;
        }
        // Another computer can take its time to answer, or be gone: what is
        // told of this one does not wait for it.
        let orders = self.orders.clone();
        let session = notice.session.clone();
        let asking = thread::Builder::new()
            .name("gypaete-tray-place".to_owned())
            .spawn(move || {
                let label = place.label();
                let _ = orders.send(Order::Show(notice, Place::Called(label)));
            });
        if let Err(error) = asking {
            log::warn!("the user was not told of {session}: {error}");
        }
    }

    /// Takes back the notifications of a session, but for those that are
    /// about something to keep.
    pub(crate) fn keep(&self, session: &SessionId, to_keep: impl Fn(&Subject) -> bool) {
        self.take_back(|shown| shown.session == *session && !to_keep(&shown.subject));
    }

    /// Takes back those of the questions of a computer, `None` being this
    /// one, that are not open any more.
    pub(crate) fn keep_questions(&self, computer: Option<&str>, is_open: impl Fn(u64) -> bool) {
        self.take_back(|shown| {
            computer_of(shown.session.as_str()) == computer
                && matches!(shown.subject, Subject::Question(id) if !is_open(id))
        });
    }

    /// Takes back the notifications of the sessions of a computer that are
    /// not there.
    pub(crate) fn keep_those_of(
        &self,
        computer: Option<&str>,
        is_there: impl Fn(&SessionId) -> bool,
    ) {
        self.take_back(|shown| {
            computer_of(shown.session.as_str()) == computer && !is_there(&shown.session)
        });
    }

    /// Takes back those of the other computers, but those that are to be
    /// kept.
    pub(crate) fn keep_computers(&self, to_keep: impl Fn(&str) -> bool) {
        self.take_back(|shown| {
            computer_of(shown.session.as_str()).is_some_and(|computer| !to_keep(computer))
        });
    }

    /// Takes back all of them: nobody will be there to be told of a click.
    pub(crate) fn take_all_back(&self) {
        self.take_back(|_| true);
    }

    fn take_back(&self, is_over: impl Fn(&Shown) -> bool) {
        for over in self.shown.lock().extract_if(.., |shown| is_over(shown)) {
            // One that is on its way is not shown, or closed at once.
            if let Some(sent) = over.sent {
                self.order(Order::Close(sent));
            }
        }
    }

    /// Waits for what was asked of the desktop to be done, but not for long,
    /// and returns the notifications that are there.
    pub(crate) fn settle(&self) -> Vec<Shown> {
        let (sender, done) = mpsc::channel();
        self.order(Order::Settle(sender));
        if done.recv_timeout(LAST_WORDS).is_err() {
            log::warn!("the desktop takes too long to show or to close notifications");
        }
        self.shown.lock().clone()
    }

    fn order(&self, order: Order) {
        // The thread is there as long as this is.
        let _ = self.orders.send(order);
    }
}

fn obey(bus: &Connection, orders: &Receiver<Order>, shown: &AllShown) {
    for order in orders {
        match order {
            Order::Show(notice, place) => {
                let is_over = || !shown.lock().iter().any(|shown| shown.is(&notice));
                if is_over() {
                    continue;
                }
                let title = match &place {
                    Place::Here(place) => notice.title(&place.label()),
                    Place::Called(label) => notice.title(label),
                };
                let _arriving = shown.arriving();
                let sent = match notify(bus, &title, &notice.body) {
                    Ok(sent) => sent,
                    Err(error) => {
                        log::warn!("the user was not told of {}: {error}", notice.session);
                        shown.lock().retain(|shown| !shown.is(&notice));
                        continue;
                    }
                };
                let mut shown = shown.lock();
                match shown.iter_mut().find(|shown| shown.is(&notice)) {
                    Some(shown) => shown.sent = Some(sent),
                    // Over in the meantime.
                    None => {
                        drop(shown);
                        close(bus, &sent);
                    }
                }
            }
            Order::Close(sent) => close(bus, &sent),
            Order::Settle(done) => {
                let _ = done.send(());
            }
        }
    }
}

fn notify(bus: &Connection, title: &str, body: &str) -> zbus::Result<Sent> {
    let icon = "";
    // Each is a new one, which the desktop shows as such.
    let replaces = 0u32;
    let actions = [DEFAULT_ACTION, DEFAULT_ACTION];
    let hints = HashMap::<&str, Value<'_>>::new();
    // How long it is shown is for the desktop to choose.
    let expires = -1i32;
    let reply = bus.call_method(
        Some(INTERFACE),
        PATH,
        Some(INTERFACE),
        "Notify",
        &(
            APP_NAME,
            replaces,
            icon,
            title,
            body,
            &actions[..],
            hints,
            expires,
        ),
    )?;
    let server = reply.header().sender().map(ToString::to_string);
    Ok(Sent {
        server: server.unwrap_or_default(),
        id: reply.body().deserialize()?,
    })
}

fn close(bus: &Connection, sent: &Sent) {
    // By the name of its own of the program that shows it: another one that
    // took its place knows nothing of it.
    let closed = bus.call_method(
        Some(sent.server.as_str()),
        PATH,
        Some(INTERFACE),
        "CloseNotification",
        &(sent.id,),
    );
    if let Err(error) = closed {
        log::info!("a notification was not closed: {error}");
    }
}

/// Listens to the desktop until the session bus is no more.
fn listen(
    messages: MessageIterator,
    shown: &AllShown,
    clicked: impl Fn(SessionId, Option<String>),
) {
    // Said just before the click it goes with.
    let mut token: Option<(Sent, String)> = None;
    for message in messages {
        let Ok(message) = message else {
            return;
        };
        let header = message.header();
        if header
            .interface()
            .is_none_or(|interface| interface.as_str() != INTERFACE)
        {
            continue;
        }
        let Some((server, member)) = header.sender().zip(header.member()) else {
            continue;
        };
        let body = message.body();
        let from = |id| Sent {
            server: server.to_string(),
            id,
        };
        match member.as_str() {
            "ActivationToken" => {
                if let Ok((id, given)) = body.deserialize::<(u32, String)>() {
                    token = Some((from(id), given));
                }
            }
            "ActionInvoked" => {
                let Ok((id, action)) = body.deserialize::<(u32, String)>() else {
                    continue;
                };
                let sent = Some(from(id));
                drop(shown.arriving());
                let session = shown
                    .lock()
                    .iter()
                    .find(|shown| shown.sent == sent)
                    .map(|shown| shown.session.clone());
                let token = token.take().filter(|(of, _)| Some(of) == sent.as_ref());
                if let Some(session) = session
                    && action == DEFAULT_ACTION
                {
                    clicked(session, token.map(|(_, token)| token));
                }
            }
            "NotificationClosed" => {
                if let Ok((id, _reason)) = body.deserialize::<(u32, u32)>() {
                    let sent = Some(from(id));
                    drop(shown.arriving());
                    shown.lock().retain(|shown| shown.sent != sent);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_kept_as_a_line_once_the_desktop_has_it() {
        let shown = Shown {
            session: SessionId::new("3"),
            subject: Subject::Status(1_700),
            sent: Some(Sent {
                server: ":1.23".to_owned(),
                id: 45,
            }),
        };
        let line = shown.to_line().expect("the desktop has it");
        assert_eq!(line, "shown 3 status 1700 :1.23 45");
        assert_eq!(Shown::from_line(&line), Some(shown.clone()));
        let on_its_way = Shown {
            sent: None,
            ..shown
        };
        assert_eq!(on_its_way.to_line(), None);
        for unknown in ["", "shown", "shown 3 status 1700", "told 3 status 1700"] {
            assert_eq!(Shown::from_line(unknown), None, "{unknown:?}");
        }
    }
}
