//! The paired computers, as the daemon follows them (ADR 0053): one thread
//! for each, which waits to be told that something moved, there or here.
//!
//! How they are reached is not known here: it goes through the link, which
//! only a client of it knows.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_git::Source;
use gypaete_proto::MainBranch;

use crate::mains::same;
use crate::registry::Event;
use crate::repositories::Repositories;

/// A paired computer, as the link sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PairedComputer {
    /// The name this computer gave it.
    pub name: String,
    /// The user wants no connection with it for now, or with any.
    pub closed: bool,
    /// It is heard on the local network.
    pub heard: bool,
    /// How many connections it has to this one.
    pub connections_in: u64,
}

/// What a computer that is followed tells without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromComputer {
    /// Where all its main branches are now.
    Mains(Vec<MainBranch>),
    /// The connection to it is lost.
    Gone,
}

/// A connection to the daemon of another computer. Dropping it hangs up.
pub trait Following: Send {
    /// Asks where its main branches are.
    fn mains(&self) -> Result<Vec<MainBranch>, String>;
}

/// The paired computers, and how the daemon reaches them.
pub trait OtherComputers: Send + Sync {
    /// Has `told` called with the paired computers, now and whenever
    /// something of them changes; with `None` when nothing tells, because no
    /// link runs.
    fn watch(&self, told: Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>);

    /// Connects to the daemon of a computer. `told` is called with what it
    /// tells from the moment [`Following::mains`] is first asked.
    fn follow(
        &self,
        computer: &str,
        told: Box<dyn Fn(FromComputer) + Send + Sync>,
    ) -> Result<Box<dyn Following>, String>;

    /// Where git fetches a repository of a computer from.
    fn source(&self, computer: &str, repository: &str) -> Result<Source, String>;
}

impl std::fmt::Debug for dyn OtherComputers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OtherComputers")
    }
}

/// What the thread that follows a computer is told.
pub(crate) enum Word {
    /// It may answer now, or it asked for the main branches here.
    Reach,
    /// A main branch moved here, or what was in its way may be gone.
    Moved,
    /// Ask it again: whoever waits is hung up on once that is done.
    Refresh(SyncSender<()>),
    /// The connection of this number told something.
    Told(u64, FromComputer),
    Stop,
}

/// How long a new worktree waits for the main branches of the computers
/// that answer.
const REFRESH: Duration = Duration::from_secs(2);

/// Has the main branches that are followed asked for again, before
/// something is made from the ones here.
#[derive(Default)]
pub(crate) struct Refresher(pub(crate) Vec<Sender<Word>>);

impl Refresher {
    /// Returns once each computer that answers was followed, or after a
    /// while: what is waited for is only better, not needed.
    pub(crate) fn wait(self) {
        let (done, waiting) = mpsc::sync_channel(1);
        for words in self.0 {
            let _ = words.send(Word::Refresh(done.clone()));
        }
        drop(done);
        let deadline = Instant::now() + REFRESH;
        if let Err(RecvTimeoutError::Timeout) =
            waiting.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            log::info!("a computer takes too long to say where its main branches are");
        }
    }
}

/// Starts the thread that follows a computer. Returns how it is told things.
pub(crate) fn start(
    computer: String,
    others: Arc<dyn OtherComputers>,
    repositories: Arc<Repositories>,
    events: SyncSender<Event>,
) -> Option<Sender<Word>> {
    let (words, told) = mpsc::channel();
    let follower = Follower {
        computer,
        others,
        repositories,
        events,
        words: words.clone(),
        number: 0,
        following: None,
        theirs: Vec::new(),
    };
    thread::Builder::new()
        .name("gypaete-other".to_owned())
        .spawn(move || follower.run(&told))
        .inspect_err(|error| log::error!("failed to start a thread to follow a computer: {error}"))
        .ok()?;
    Some(words)
}

struct Follower {
    computer: String,
    others: Arc<dyn OtherComputers>,
    repositories: Arc<Repositories>,
    events: SyncSender<Event>,
    words: Sender<Word>,
    /// Numbers the connections, to tell what an earlier one still says.
    number: u64,
    following: Option<Box<dyn Following>>,
    /// Where its main branches are, as it last told.
    theirs: Vec<MainBranch>,
}

/// What a batch of words comes to.
#[derive(Default)]
struct Batch {
    stop: bool,
    reach: bool,
    look: bool,
    /// It told something meanwhile.
    told: bool,
    waiting: Vec<SyncSender<()>>,
}

impl Follower {
    fn run(mut self, words: &Receiver<Word>) {
        self.repositories.recall_mains(&self.computer);
        let _ = self.events.send(Event::OtherMains);
        while let Ok(word) = words.recv() {
            let mut batch = Batch::default();
            self.take(word, &mut batch);
            self.take_all(words, &mut batch);
            if batch.stop {
                return;
            }
            if batch.reach || (!batch.waiting.is_empty() && self.following.is_some()) {
                self.ask(words, &mut batch);
            }
            if batch.stop {
                return;
            }
            if batch.look && self.following.is_some() {
                self.look();
            }
            // Whoever waits is hung up on here.
        }
    }

    fn take_all(&mut self, words: &Receiver<Word>, batch: &mut Batch) {
        while let Ok(word) = words.try_recv() {
            self.take(word, batch);
        }
    }

    fn take(&mut self, word: Word, batch: &mut Batch) {
        match word {
            Word::Reach => batch.reach = true,
            Word::Moved => batch.look = true,
            Word::Refresh(done) => batch.waiting.push(done),
            Word::Told(number, _) if number != self.number => {}
            Word::Told(_, FromComputer::Mains(mains)) => {
                self.theirs = mains;
                batch.look = true;
                batch.told = true;
            }
            Word::Told(_, FromComputer::Gone) => self.lose(),
            Word::Stop => batch.stop = true,
        }
    }

    fn lose(&mut self) {
        if self.following.take().is_some() {
            log::info!(
                "the main branches of {} are not followed now",
                self.computer
            );
        }
        if self.repositories.mains.gone(&self.computer) {
            let _ = self.events.send(Event::OtherMains);
        }
    }

    /// Asks where its main branches are, through a new connection when there
    /// is none, or when the one there is does not answer any more.
    fn ask(&mut self, words: &Receiver<Word>, batch: &mut Batch) {
        let mut connected = false;
        loop {
            if self.following.is_none() {
                if !batch.reach || std::mem::replace(&mut connected, true) {
                    return;
                }
                self.connect();
            }
            let Some(following) = &self.following else {
                return;
            };
            match following.mains() {
                Ok(mains) => {
                    // What it told before it answered is older than the
                    // answer, and cannot be told from what came after: it
                    // is asked again then.
                    batch.told = false;
                    self.take_all(words, batch);
                    if batch.stop {
                        return;
                    }
                    if self.following.is_some() && !batch.told {
                        self.theirs = mains;
                        batch.look = true;
                        return;
                    }
                }
                Err(error) => {
                    log::info!("{} does not tell its main branches: {error}", self.computer);
                    self.lose();
                }
            }
        }
    }

    fn connect(&mut self) {
        self.number += 1;
        let (number, words) = (self.number, self.words.clone());
        let told = move |said| {
            let _ = words.send(Word::Told(number, said));
        };
        match self.others.follow(&self.computer, Box::new(told)) {
            Ok(following) => {
                log::info!("the main branches of {} are followed", self.computer);
                self.following = Some(following);
            }
            Err(error) => log::info!("{} is not followed: {error}", self.computer),
        }
    }

    /// Follows each repository that both computers have.
    fn look(&self) {
        let known = match self.repositories.load() {
            Ok(known) => known,
            Err(error) => {
                log::warn!("{}", error.message);
                return;
            }
        };
        let mut news = false;
        for (known, theirs) in same(&known, &self.theirs) {
            let from = match self.others.source(&self.computer, &theirs.repository) {
                Ok(from) => from,
                Err(error) => {
                    log::warn!("cannot fetch from {}: {error}", self.computer);
                    return;
                }
            };
            let followed = self
                .repositories
                .follow_main(known, &self.computer, theirs, &from);
            if followed.forward {
                let _ = self.events.send(Event::BroughtForward {
                    repository: known.name.clone(),
                });
            }
            news |= followed.news;
        }
        if news {
            let _ = self.events.send(Event::OtherMains);
        }
    }
}
