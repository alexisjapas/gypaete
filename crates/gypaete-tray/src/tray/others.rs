//! The other computers of the user (ADR 0050, ADR 0052): the icon holds one
//! connection to the daemon of each, through the link, and counts and tells
//! what happens there as it does for this one.
//!
//! The icon starts neither the link nor a daemon, here or there: what the
//! user stopped on another computer stays stopped, and is heard of again
//! once a daemon runs there. A computer is tried when the link says
//! something that makes it worth it, and when its connection is lost; never
//! on a timer. Whatever waits for it does so on a thread of its own: one
//! that does not answer holds nothing back.

use std::thread;

use gypaete_client::names::Computer;
use gypaete_client::{
    Client, ClientError, ClientEvent, LinkStatus, Listing, PairedComputer, Question, SessionInfo,
    reach_computer,
};

use super::{Build, Connected, Event, SOFTWARE, Tray, open_questions};
use crate::describe;
use crate::shown::Elsewhere;

/// What the icon knows of the other computers.
#[derive(Default)]
pub(super) struct Others {
    /// What the link last said; `None` while none runs.
    link: Option<LinkStatus>,
    /// The paired computers, in the order of their list.
    computers: Vec<Other>,
    /// How many connections were tried, to tell them apart.
    tried: u64,
}

struct Other {
    computer: Computer,
    /// The connection there is or that is tried: what another one still
    /// reports is left.
    number: u64,
    state: State,
    /// It became worth trying while it was being tried: it is tried once
    /// more if that fails.
    again: bool,
    /// What its agents ask is being asked for.
    listing: Listing,
}

enum State {
    /// It does not answer.
    Away,
    /// It is being connected to, or waited for. With what it reported
    /// before what it has was taken in.
    Reaching(Vec<ClientEvent>),
    Connected(Box<Connected>),
}

/// A computer that answered, with what it has.
pub(super) struct Reached {
    client: Client,
    sessions: Vec<SessionInfo>,
    questions: Option<Vec<Question>>,
}

impl Others {
    /// Those that answer, for what is shown.
    pub(super) fn shown(&self) -> Vec<Elsewhere<'_>> {
        let connected = self.computers.iter().filter_map(Other::connected);
        connected
            .map(|known| Elsewhere {
                sessions: &known.sessions,
                questions: &known.questions,
            })
            .collect()
    }

    pub(super) fn any_answers(&self) -> bool {
        self.computers.iter().any(|one| one.connected().is_some())
    }

    pub(super) fn connected(&self, name: &str) -> Option<&Connected> {
        let mut computers = self.computers.iter();
        computers
            .find(|other| other.computer.name() == Some(name))?
            .connected()
    }

    pub(super) fn connected_mut(&mut self, name: &str) -> Option<&mut Connected> {
        match &mut self.named(name)?.state {
            State::Connected(connected) => Some(connected),
            State::Away | State::Reaching(_) => None,
        }
    }

    fn named(&mut self, name: &str) -> Option<&mut Other> {
        let mut computers = self.computers.iter_mut();
        computers.find(|other| other.computer.name() == Some(name))
    }

    fn numbered(&mut self, number: u64) -> Option<&mut Other> {
        let mut computers = self.computers.iter_mut();
        computers.find(|other| other.number == number)
    }
}

impl Other {
    fn connected(&self) -> Option<&Connected> {
        match &self.state {
            State::Connected(connected) => Some(connected),
            State::Away | State::Reaching(_) => None,
        }
    }
}

impl Tray {
    /// Takes in what the link says: which computers are paired, and which
    /// are worth trying.
    pub(super) fn link_said(&mut self, status: Option<LinkStatus>) {
        let Some(status) = status else {
            // Its connections hang up as it stops: each says so.
            self.others.link = None;
            return;
        };
        let paired = status.paired_since(self.others.link.as_ref());
        let mut before = std::mem::take(&mut self.others.computers);
        let mut worth_trying = Vec::new();
        for one in paired {
            let PairedComputer {
                computer,
                worth_trying: worth_it,
                ..
            } = one;
            let known = before.iter().position(|other| other.computer == computer);
            if worth_it {
                worth_trying.push(computer.clone());
            }
            self.others.computers.push(match known {
                Some(at) => before.remove(at),
                None => Other {
                    computer,
                    number: 0,
                    state: State::Away,
                    again: false,
                    listing: Listing::default(),
                },
            });
        }
        self.others.link = Some(status);
        // Those that are no longer paired go, with their connection and all
        // that was told of them.
        drop(before);
        let paired = &self.others.computers;
        let is_paired = |name: &str| {
            let mut paired = paired.iter();
            paired.any(|other| other.computer.name() == Some(name))
        };
        self.news.keep_computers(is_paired);
        self.notifications.keep_computers(is_paired);
        for computer in worth_trying {
            self.reach(&computer);
        }
    }

    /// Connects to a computer that does not answer, away from the loop.
    fn reach(&mut self, computer: &Computer) {
        let Some(name) = computer.name() else {
            return;
        };
        // Without a link there is no way to it.
        let Some(link) = &self.others.link else {
            return;
        };
        if link.why_not_tried(name).is_some() {
            return;
        }
        self.others.tried += 1;
        let number = self.others.tried;
        let Some(other) = self.others.named(name) else {
            return;
        };
        if !matches!(other.state, State::Away) {
            other.again = true;
            return;
        }
        other.number = number;
        other.again = false;
        other.listing = Listing::default();
        other.state = State::Reaching(Vec::new());

        let (directory, computer) = (self.directory.clone(), computer.clone());
        let (events, reported) = (self.events.clone(), self.events.clone());
        let on_event = move |event| {
            let _ = reported.send(Event::Elsewhere(number, Box::new(event)));
        };
        let reaching = thread::Builder::new()
            .name("gypaete-tray-reach".to_owned())
            .spawn(move || {
                let reached = reach_computer(&directory, &computer, &SOFTWARE, true, on_event);
                let reached = reached.map(|(client, sessions)| Reached {
                    questions: open_questions(&client, &computer),
                    client,
                    sessions,
                });
                let _ = events.send(Event::Reached(number, Box::new(reached)));
            });
        if let Err(error) = reaching {
            log::warn!("cannot connect to another computer: {error}");
            if let Some(other) = self.others.numbered(number) {
                other.state = State::Away;
            }
        }
    }

    /// A computer that was tried answered, or cannot be reached.
    pub(super) fn reached(&mut self, number: u64, reached: Result<Reached, ClientError>) {
        let Some(other) = self.others.numbered(number) else {
            return;
        };
        let computer = other.computer.clone();
        let name = computer.name().unwrap_or_default();
        let State::Reaching(early) = std::mem::replace(&mut other.state, State::Away) else {
            return;
        };
        let Reached {
            client,
            sessions,
            questions,
        } = match reached {
            Ok(reached) => reached,
            Err(error) => {
                log::info!("{name} is not followed: {}", describe(&error));
                if other.again {
                    self.reach(&computer);
                }
                return;
            }
        };
        log::info!("{name} is followed");
        other.again = false;
        other.state = State::Connected(Box::new(Connected {
            client,
            sessions,
            questions: Vec::new(),
            build: Build::Same,
        }));
        self.catch_up(&computer);
        if let Some(questions) = questions {
            self.asked_of_the_user(&computer, questions);
        }
        for event in early {
            self.heard_elsewhere(number, event);
        }
    }

    /// What the daemon of another computer reported.
    pub(super) fn heard_elsewhere(&mut self, number: u64, event: ClientEvent) {
        let Some(other) = self.others.numbered(number) else {
            return;
        };
        let computer = other.computer.clone();
        match &mut other.state {
            State::Away => return,
            State::Reaching(early) => {
                early.push(event);
                return;
            }
            State::Connected(_) => {}
        }
        match event {
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                self.session_reported(&computer, info);
            }
            ClientEvent::SessionRemoved(session) => self.session_removed(&computer, &session),
            ClientEvent::QuestionsChanged => self.ask_elsewhere(number),
            ClientEvent::WorktreesChanged
            | ClientEvent::AgentsChanged
            | ClientEvent::UsageChanged
            | ClientEvent::MainsChanged(_)
            | ClientEvent::Activity(_)
            | ClientEvent::MergedTogether(_)
            // That computer stops everything, and this one goes on.
            | ClientEvent::Quitting => {}
            ClientEvent::Disconnected => {
                log::info!("{} is lost", computer.name().unwrap_or_default());
                // What was told of it is kept: it may still be so, and what
                // happens there meanwhile is told once it answers. Its
                // daemon may be being replaced, and is then waited for.
                other.state = State::Away;
                self.reach(&computer);
            }
        }
    }

    /// Asks another computer again for what its agents ask, away from the
    /// loop.
    fn ask_elsewhere(&mut self, number: u64) {
        let Some(other) = self.others.numbered(number) else {
            return;
        };
        let State::Connected(connected) = &other.state else {
            return;
        };
        let client = connected.client.clone();
        if !other.listing.begins() {
            return;
        }
        let (computer, events) = (other.computer.clone(), self.events.clone());
        let asking = thread::Builder::new()
            .name("gypaete-tray-questions".to_owned())
            .spawn(move || {
                let questions = open_questions(&client, &computer);
                let _ = events.send(Event::AskedElsewhere(number, questions));
            });
        if let Err(error) = asking {
            log::warn!("cannot tell what is asked on another computer: {error}");
            other.listing.ends();
        }
    }

    /// Another computer said what its agents ask.
    pub(super) fn asked_elsewhere(&mut self, number: u64, questions: Option<Vec<Question>>) {
        let Some(other) = self.others.numbered(number) else {
            return;
        };
        let again = other.listing.ends();
        let computer = other.computer.clone();
        if let Some(questions) = questions {
            self.asked_of_the_user(&computer, questions);
        }
        if again {
            self.ask_elsewhere(number);
        }
    }
}
