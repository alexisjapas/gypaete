//! The paired computers, as the daemon follows them (ADR 0053): one thread
//! for each, which waits to be told that something moved, there or here.
//! A daemon that does not run there is not started, since the user may have
//! stopped it: it is waited for, on a thread beside, as long as the computer
//! can be reached.
//!
//! How they are reached is not known here: it goes through the link, which
//! only a client of it knows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_git::Source;
use gypaete_proto::{MainBranch, SessionInfo, WorktreeInfo};

use crate::mains::same;
use crate::on_topic::Place;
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
    /// An agent appeared there, or a session was closed: told once
    /// [`Following::watch`] was asked.
    Agents,
    /// The connection to it is lost.
    Gone,
}

/// A connection through which the daemon of another computer is waited for.
pub trait Reaching: Send + Sync {
    /// Returns once its daemon answers. When none runs there, none is
    /// started: this waits for one, until the way there is lost or this is
    /// given up. `told` is called with what that daemon tells from the
    /// moment [`Following::mains`] is first asked. Asked once.
    fn wait(
        &self,
        told: Box<dyn Fn(FromComputer) + Send + Sync>,
    ) -> Result<Box<dyn Following>, String>;

    /// Has [`Reaching::wait`] end at once, and hangs up on what came of it.
    fn give_up(&self);
}

/// A connection to the daemon of another computer. Dropping it hangs up.
pub trait Following: Send {
    /// Asks where its main branches are.
    fn mains(&self) -> Result<Vec<MainBranch>, String>;

    /// The sessions there, and the worktrees of one of its repositories, by
    /// the name it has there.
    fn place(&self, repository: &str) -> Result<(Vec<SessionInfo>, Vec<WorktreeInfo>), String>;

    /// Has it tell when an agent appears there or goes, from now on.
    fn watch(&self) -> Result<(), String>;
}

/// The paired computers, and how the daemon reaches them.
pub trait OtherComputers: Send + Sync {
    /// Has `told` called with the paired computers, now and whenever
    /// something of them changes; with `None` when nothing tells, because no
    /// link runs.
    fn watch(&self, told: Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>);

    /// Begins to connect to the daemon of a computer, without waiting for
    /// that computer.
    fn reach(&self, computer: &str) -> Result<Arc<dyn Reaching>, String>;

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
    /// Who is at work there on the repository that is at this path here.
    /// Whoever waits is hung up on when that cannot be told.
    Who(PathBuf, SyncSender<Place>),
    /// Have it tell when an agent appears there or goes, now and each time it
    /// is connected again.
    Watch,
    /// The user wants no connection with it for now, or no link runs.
    Closed,
    /// The connection of this number is there, or could not be.
    Reached(u64, Result<Box<dyn Following>, String>),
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

/// Asks the paired computers who is at work there.
pub(crate) struct Asker(pub(crate) Vec<Sender<Word>>);

impl Asker {
    /// What those that answer say of the repository that is at `path` here.
    /// The others are waited for as long as a new worktree waits for them.
    pub(crate) fn ask(self, path: &Path) -> Vec<Place> {
        let (answer, answers) = mpsc::sync_channel(self.0.len());
        for words in self.0 {
            let _ = words.send(Word::Who(path.to_owned(), answer.clone()));
        }
        drop(answer);
        let deadline = Instant::now() + REFRESH;
        let mut places = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match answers.recv_timeout(left) {
                Ok(place) => places.push(place),
                Err(RecvTimeoutError::Disconnected) => return places,
                Err(RecvTimeoutError::Timeout) => {
                    log::info!("a computer takes too long to say who is at work there");
                    return places;
                }
            }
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
        reaching: None,
        again: false,
        closed: false,
        following: None,
        answered: false,
        theirs: Vec::new(),
        watches: false,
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
    /// The connection that is not there yet, which a thread waits for.
    reaching: Option<Arc<dyn Reaching>>,
    /// Something said meanwhile that it can be reached.
    again: bool,
    /// It is not to be reached until it is said that it may answer.
    closed: bool,
    following: Option<Box<dyn Following>>,
    /// It told its main branches through this connection.
    answered: bool,
    /// Where its main branches are, as it last told.
    theirs: Vec<MainBranch>,
    /// It is to tell when an agent appears there.
    watches: bool,
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.give_up();
    }
}

/// What a batch of words comes to.
#[derive(Default)]
struct Batch {
    stop: bool,
    reach: bool,
    /// It is connected since, and was not asked yet.
    ask: bool,
    look: bool,
    /// It told something meanwhile.
    told: bool,
    waiting: Vec<SyncSender<()>>,
    asked: Vec<(PathBuf, SyncSender<Place>)>,
    watch: bool,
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
            if batch.reach || batch.ask || !batch.waiting.is_empty() {
                self.ask(words, &mut batch);
            }
            if batch.stop {
                return;
            }
            if batch.reach && self.following.is_none() {
                self.reach();
            }
            // Before anything is fetched, which can take long.
            for (path, answer) in batch.asked.drain(..) {
                if let Some(place) = self.place(&path) {
                    let _ = answer.try_send(place);
                }
            }
            if batch.look && self.following.is_some() {
                self.look();
            }
            if batch.ask || batch.watch {
                self.watch();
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
            Word::Reach => {
                self.closed = false;
                batch.reach = true;
            }
            Word::Closed => {
                self.closed = true;
                batch.reach = false;
                self.give_up();
            }
            Word::Moved => batch.look = true,
            Word::Refresh(done) => batch.waiting.push(done),
            Word::Who(path, answer) => batch.asked.push((path, answer)),
            Word::Watch => {
                self.watches = true;
                batch.watch = true;
            }
            Word::Reached(number, _) | Word::Told(number, _) if number != self.number => {}
            Word::Reached(_, reached) => {
                self.reaching = None;
                let again = std::mem::take(&mut self.again);
                match reached {
                    Ok(following) => {
                        log::info!("the main branches of {} are followed", self.computer);
                        self.following = Some(following);
                        self.answered = false;
                        batch.ask = true;
                    }
                    Err(error) => {
                        log::info!("{} is not followed: {error}", self.computer);
                        batch.reach |= again;
                    }
                }
            }
            Word::Told(_, FromComputer::Mains(mains)) => {
                self.theirs = mains;
                batch.look = true;
                batch.told = true;
            }
            Word::Told(_, FromComputer::Agents) => {
                let _ = self.events.send(Event::AgentsElsewhere);
            }
            Word::Told(_, FromComputer::Gone) => batch.reach |= self.lose(),
            Word::Stop => batch.stop = true,
        }
    }

    /// The connection is over. Whether to reach that computer again now: its
    /// daemon may only have stopped, and is then waited for. One that never
    /// told anything would be lost again at once, again and again.
    fn lose(&mut self) -> bool {
        let had_answered = std::mem::take(&mut self.answered);
        if self.following.take().is_some() {
            log::info!(
                "the main branches of {} are not followed now",
                self.computer
            );
        }
        if self.repositories.mains.gone(&self.computer) {
            let _ = self.events.send(Event::OtherMains);
        }
        had_answered && !self.closed
    }

    /// Asks where its main branches are, if it is connected.
    fn ask(&mut self, words: &Receiver<Word>, batch: &mut Batch) {
        while let Some(following) = &self.following {
            match following.mains() {
                Ok(mains) => {
                    self.answered = true;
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
                    batch.reach |= self.lose();
                }
            }
        }
    }

    /// Connects to it on a thread of its own, which can have to wait for as
    /// long as no daemon runs there: this one goes on being told things.
    fn reach(&mut self) {
        if self.reaching.is_some() {
            self.again = true;
            return;
        }
        let reaching = match self.others.reach(&self.computer) {
            Ok(reaching) => reaching,
            Err(error) => {
                log::info!("{} is not followed: {error}", self.computer);
                return;
            }
        };
        self.number += 1;
        let (number, words) = (self.number, self.words.clone());
        let waiting = Arc::clone(&reaching);
        let spawned = thread::Builder::new()
            .name("gypaete-other-reach".to_owned())
            .spawn(move || {
                let tell = words.clone();
                let told = move |said| {
                    let _ = tell.send(Word::Told(number, said));
                };
                let reached = waiting.wait(Box::new(told));
                // When nobody follows it any more, this hangs up.
                let _ = words.send(Word::Reached(number, reached));
            });
        match spawned {
            Ok(_) => self.reaching = Some(reaching),
            Err(error) => log::error!("failed to start a thread to reach a computer: {error}"),
        }
    }

    /// Waits for its daemon no longer.
    fn give_up(&mut self) {
        self.again = false;
        if let Some(reaching) = self.reaching.take() {
            // What it comes to is not waited for any more.
            self.number += 1;
            reaching.give_up();
        }
    }

    /// Has it tell when an agent appears there or goes, if that is wanted and
    /// it is connected. Some may have before.
    fn watch(&self) {
        let Some(following) = self.following.as_ref().filter(|_| self.watches) else {
            return;
        };
        match following.watch() {
            Ok(()) => drop(self.events.send(Event::AgentsElsewhere)),
            Err(error) => log::info!("{} does not tell its sessions: {error}", self.computer),
        }
    }

    /// Who is at work there on the repository that is at `path` here.
    fn place(&self, path: &Path) -> Option<Place> {
        let following = self.following.as_ref()?;
        let known = self.repositories.load().ok()?;
        let both = same(&known, &self.theirs);
        let (_, theirs) = both.iter().find(|(here, _)| here.path == path)?;
        let (sessions, worktrees) = following
            .place(&theirs.repository)
            .inspect_err(|error| {
                log::info!(
                    "{} does not say who is at work there: {error}",
                    self.computer
                );
            })
            .ok()?;
        Some(Place {
            computer: self.computer.clone(),
            repository: theirs.repository.clone(),
            sessions,
            worktrees,
        })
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use gypaete_git::{GhCli, GitCli};

    use super::*;

    /// The longest a test waits for something that comes at once.
    const PATIENCE: Duration = Duration::from_secs(20);

    type Reply = Result<Box<dyn Following>, String>;

    /// One attempt to connect, as the test sees it.
    struct Attempt {
        /// Its daemon runs, or the way there is lost; dropped, it is lost.
        comes: Sender<Reply>,
        told: Box<dyn Fn(FromComputer) + Send + Sync>,
        /// Hung up on once the thread that waited has ended its wait.
        over: Receiver<()>,
    }

    /// Computers whose daemons do not run until the test says so.
    struct Stopped(Mutex<Sender<Attempt>>);

    struct Wait {
        attempts: Mutex<Sender<Attempt>>,
        given_up: Sender<Reply>,
        comes: Mutex<Receiver<Reply>>,
    }

    impl OtherComputers for Stopped {
        fn watch(&self, _: Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>) {}

        fn reach(&self, _: &str) -> Result<Arc<dyn Reaching>, String> {
            let (given_up, comes) = mpsc::channel();
            let attempts = self.0.lock().expect("not poisoned").clone();
            Ok(Arc::new(Wait {
                attempts: Mutex::new(attempts),
                given_up,
                comes: Mutex::new(comes),
            }))
        }

        fn source(&self, _: &str, _: &str) -> Result<Source, String> {
            Err("nothing is fetched here".to_owned())
        }
    }

    impl Reaching for Wait {
        fn wait(&self, told: Box<dyn Fn(FromComputer) + Send + Sync>) -> Reply {
            let (_waits, over) = mpsc::channel();
            let comes = self.given_up.clone();
            let attempt = Attempt { comes, told, over };
            let attempts = self.attempts.lock().expect("not poisoned").clone();
            attempts.send(attempt).expect("the test goes on");
            let comes = self.comes.lock().expect("not poisoned");
            comes.recv().expect("this holds a sender")
        }

        fn give_up(&self) {
            let _ = self.given_up.send(Err("given up".to_owned()));
        }
    }

    /// A daemon that runs, and tells that it has no main branch, or that it
    /// cannot tell.
    struct Runs {
        tells: bool,
        asked: Sender<()>,
    }

    impl Following for Runs {
        fn mains(&self) -> Result<Vec<MainBranch>, String> {
            let _ = self.asked.send(());
            let answers = self.tells.then(Vec::new);
            answers.ok_or_else(|| "it is too old".to_owned())
        }

        fn place(&self, _: &str) -> Result<(Vec<SessionInfo>, Vec<WorktreeInfo>), String> {
            Err("it is too old".to_owned())
        }

        fn watch(&self) -> Result<(), String> {
            Ok(())
        }
    }

    struct Bench {
        words: Sender<Word>,
        attempts: Receiver<Attempt>,
        _events: Receiver<Event>,
    }

    impl Bench {
        /// Follows a computer whose daemon is stopped.
        fn new() -> Self {
            let (tell, attempts) = mpsc::channel();
            let (events, _events) = mpsc::sync_channel(64);
            // No repository is known there: git is never run.
            let nowhere = Path::new("/nowhere").to_owned();
            let git = Arc::new(GitCli::default());
            let repositories = Repositories::new(
                git,
                Arc::new(GhCli::new("/nowhere/gh")),
                nowhere,
                crate::LeakTools::default(),
            );
            let others = Arc::new(Stopped(Mutex::new(tell)));
            let words = start("desktop".to_owned(), others, Arc::new(repositories), events);
            Self {
                words: words.expect("a thread"),
                attempts,
                _events,
            }
        }

        fn say(&self, word: Word) {
            self.words.send(word).expect("it is followed");
        }

        fn attempt(&self) -> Attempt {
            let attempt = self.attempts.recv_timeout(PATIENCE);
            attempt.expect("it is reached")
        }

        /// Returns once all that was said before was dealt with. Whether
        /// this took less than a new worktree waits at most.
        fn refresh(&self) -> bool {
            let begun = Instant::now();
            Refresher(vec![self.words.clone()]).wait();
            begun.elapsed() < REFRESH
        }
    }

    impl Attempt {
        /// Its daemon runs. Returns once it was asked.
        fn runs(&self, tells: bool) {
            let (asked, was_asked) = mpsc::channel();
            let daemon = Runs { tells, asked };
            self.comes.send(Ok(Box::new(daemon))).expect("it waits");
            was_asked.recv_timeout(PATIENCE).expect("it is asked");
        }

        fn is_over(&self) {
            let over = self.over.recv_timeout(PATIENCE);
            assert_eq!(over, Err(RecvTimeoutError::Disconnected));
        }
    }

    #[test]
    fn a_new_worktree_does_not_wait_for_a_computer_whose_daemon_is_stopped() {
        let bench = Bench::new();
        bench.say(Word::Reach);
        let attempt = bench.attempt();
        assert!(bench.refresh());
        assert!(attempt.over.try_recv() == Err(mpsc::TryRecvError::Empty));

        // It is followed once its daemon runs, without another attempt.
        attempt.runs(true);
        assert!(bench.refresh());
        assert!(bench.attempts.try_recv().is_err());
    }

    #[test]
    fn a_daemon_that_is_waited_for_is_given_up_with_its_follower_or_its_computer() {
        let bench = Bench::new();
        bench.say(Word::Reach);
        let first = bench.attempt();
        // Disconnected, or offline.
        bench.say(Word::Closed);
        first.is_over();
        assert!(bench.refresh());
        assert!(bench.attempts.try_recv().is_err(), "not reached again");

        // Connected again, then forgotten.
        bench.say(Word::Reach);
        let second = bench.attempt();
        bench.say(Word::Stop);
        second.is_over();
    }

    #[test]
    fn a_daemon_that_stops_is_waited_for_again() {
        let bench = Bench::new();
        bench.say(Word::Reach);
        let first = bench.attempt();
        first.runs(true);
        (first.told)(FromComputer::Gone);
        let second = bench.attempt();

        // The way there is lost meanwhile: nothing is tried until something
        // says that it may answer.
        second.comes.send(Err("lost".to_owned())).expect("it waits");
        second.is_over();
        assert!(bench.refresh());
        assert!(bench.attempts.try_recv().is_err());
        bench.say(Word::Reach);
        bench.attempt();
    }

    #[test]
    fn a_daemon_that_never_told_its_main_branches_is_not_reached_again_and_again() {
        let bench = Bench::new();
        bench.say(Word::Reach);
        let first = bench.attempt();
        first.runs(false);
        (first.told)(FromComputer::Gone);
        assert!(bench.refresh());
        assert!(bench.attempts.try_recv().is_err());
    }
}
