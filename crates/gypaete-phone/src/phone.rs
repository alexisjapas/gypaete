//! The phone: its link, the computers it follows, and what the user does
//! from it besides using a terminal.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};

use gypaete_client::names::{bare, computer_of, number_in};
use gypaete_client::{
    ClientError, LookForLeaks, PairingNews, QueryAnswer, QuestionChange, RuntimeDir, SessionId,
    ask_link, watch_link,
};
use gypaete_link::PhoneLink;
use gypaete_proto::software;
use gypaete_term::Palette;
use parking_lot::Mutex;

use crate::follow::{Hub, in_words};
use crate::screen::{Screen, ScreenWatcher};
use crate::talk::Talk;
use crate::view::{Answer, Document, Now, why_not_from_here};

/// How the phone names itself to the daemons.
pub(crate) static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete-phone"));

/// Why something was not done, in words for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum Trouble {
    #[error("{words}")]
    Said { words: String },
}

impl Trouble {
    pub(crate) fn new(words: impl Into<String>) -> Self {
        Self::Said {
            words: words.into(),
        }
    }
}

impl From<ClientError> for Trouble {
    fn from(error: ClientError) -> Self {
        Self::new(in_words(&error))
    }
}

/// Told that what the phone shows is no longer so, on a thread of its own:
/// it returns quickly.
#[uniffi::export(with_foreign)]
pub trait Watcher: Send + Sync {
    fn changed(&self);
}

/// Told how a pairing goes.
#[uniffi::export(with_foreign)]
pub trait PairingWatcher: Send + Sync {
    fn step(&self, step: PairingStep);
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PairingStep {
    /// The computer `name` was reached, and asks its user: both show `code`.
    Confirm {
        name: String,
        code: String,
    },
    Paired {
        name: String,
    },
    Failed {
        why: String,
    },
}

/// A pairing under way; dropping it gives it up.
#[derive(Debug, uniffi::Object)]
pub struct Pairing {
    _pairing: gypaete_client::Pairing,
}

#[derive(uniffi::Object)]
pub struct Phone {
    hub: Arc<Hub>,
    /// Goes after what uses it.
    link: Mutex<Option<PhoneLink>>,
}

impl std::fmt::Debug for Phone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Phone").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl Phone {
    /// Starts what the application shows. `folder` is one that only the
    /// application can read, where its key is kept; `name` is what the
    /// computers are offered to call this phone.
    #[uniffi::constructor]
    pub fn start(
        folder: String,
        name: String,
        watcher: Arc<dyn Watcher>,
    ) -> Result<Arc<Self>, Trouble> {
        #[cfg(target_os = "android")]
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("gypaete"),
        );
        let folder = PathBuf::from(folder);
        // Short: the path of a socket has a hundred bytes at most.
        let directory = RuntimeDir::new(folder.join("r"));
        let link = PhoneLink::start(directory.clone(), folder.join("data"), &name)
            .map_err(Trouble::new)?;
        let hub = Hub::new(directory.clone(), move || watcher.changed());
        let told: Weak<Hub> = Arc::downgrade(&hub);
        watch_link(&directory, move |status| {
            if let Some(hub) = told.upgrade() {
                hub.link_said(status);
            }
        })
        .map_err(|error| Trouble::new(error.to_string()))?;
        Ok(Arc::new(Self {
            hub,
            link: Mutex::new(Some(link)),
        }))
    }

    /// Everything there is to show outside of a terminal.
    pub fn now(&self) -> Now {
        self.hub.now()
    }

    /// The application went out of sight, or came back: no connection is
    /// kept meanwhile.
    pub fn rest(&self, rests: bool) {
        if let Some(link) = &*self.link.lock() {
            link.rest(rests);
        }
        self.hub.rest(rests);
    }

    /// The system says that the phone is on another network.
    pub fn network_changed(&self) {
        if let Some(link) = &*self.link.lock() {
            link.network_changed();
        }
        self.hub.try_again();
    }

    /// Tries the computers that do not answer.
    pub fn try_again(&self) {
        self.hub.try_again();
    }

    /// The theme of the phone, which its terminals have as well.
    pub fn set_dark(&self, dark: bool) {
        self.hub.set_palette(if dark {
            Palette::porphyry()
        } else {
            Palette::marble()
        });
    }

    // ------------------------------------------------------------ Computers

    /// Pairs the phone with the computer that shows `line`, as it was read
    /// from its code.
    pub fn pair(
        &self,
        line: String,
        watcher: Arc<dyn PairingWatcher>,
    ) -> Result<Arc<Pairing>, Trouble> {
        let told = move |news| {
            watcher.step(match news {
                PairingNews::Waiting { .. } => return,
                PairingNews::Code { code, from } => PairingStep::Confirm { name: from, code },
                PairingNews::Paired { name, .. } => PairingStep::Paired { name },
                PairingNews::Ended { why, help } => PairingStep::Failed {
                    why: match help {
                        Some(help) => format!("{why}. {help}"),
                        None => why,
                    },
                },
            });
        };
        // No program to start: the link runs in this process.
        let pairing =
            gypaete_client::Pairing::join(self.hub.directory(), Path::new(""), &line, told)?;
        Ok(Arc::new(Pairing { _pairing: pairing }))
    }

    /// Forgets a computer: the phone no longer reaches it. The computer lets
    /// the phone in until it is forgotten there too.
    pub fn forget(&self, computer: String) -> Result<(), Trouble> {
        let request = serde_json::json!({"ask": "forget", "name": computer});
        ask_link(self.hub.directory(), request)
            .map(|_| ())
            .map_err(|error| Trouble::new(error.to_string()))
    }

    // ------------------------------------------------------------- Questions

    /// Answers what an agent asks, one answer for each of its questions.
    /// Returns whether an agent is given it: when the one that asked is gone,
    /// the answer is kept on the computer for the user to pass on.
    pub fn answer(&self, question: u64, answers: Vec<Answer>) -> Result<bool, Trouble> {
        let client = self.hub.client_of_number(question)?;
        let to = self.hub.session_to_answer(question);
        let answers: Vec<QueryAnswer> = answers
            .into_iter()
            .map(|answer| QueryAnswer {
                choice: answer.choice.and_then(|at| usize::try_from(at).ok()),
                note: answer.note,
            })
            .collect();
        let question = number_in(question);
        if to.is_some() && client.answer(question, answers.clone(), to).is_ok() {
            return Ok(true);
        }
        client.answer(question, answers, None)?;
        Ok(false)
    }

    /// Puts a question away without an answer.
    pub fn put_away(&self, question: u64) -> Result<(), Trouble> {
        let client = self.hub.client_of_number(question)?;
        Ok(client.change_question(number_in(question), QuestionChange::PutAway)?)
    }

    /// What there is to read before answering a question.
    pub fn read_document(&self, question: u64) -> Result<Document, Trouble> {
        let client = self.hub.client_of_number(question)?;
        let document = client.read_document(number_in(question))?;
        Ok(Document {
            name: document.name,
            text: document.text,
        })
    }

    // ----------------------------------------------------- Agents, worktrees

    /// Gives an agent what the user wrote: as its next request when it is
    /// between two, and typed in its terminal otherwise.
    pub fn say(&self, screen: &Screen, session: String, words: String) -> Result<(), Trouble> {
        let words = words.trim_end();
        if words.is_empty() {
            return Ok(());
        }
        // In a dialog of its agent, what is written could be taken for a yes.
        if self.hub.waits_for_an_answer(&session) {
            return Err(Trouble::new(
                "It waits for an answer in its terminal: give it with the keys.",
            ));
        }
        if self.hub.is_at_rest(&session) {
            let client = self.hub.client(computer_of(&session).unwrap_or_default())?;
            let (first, rest) = words.split_once('\n').unwrap_or((words, ""));
            return Ok(client.tell_agent(&SessionId::new(bare(&session)), first, rest)?);
        }
        screen.write(words.to_owned());
        screen.press(crate::PhoneKey::Enter, false);
        Ok(())
    }

    /// Merges a worktree into the main branch of its computer, at the commit
    /// the user saw. Nothing is pushed. Refused when there is something to
    /// read or to decide first.
    pub fn merge(&self, repository: String, worktree: String, head: String) -> Result<(), Trouble> {
        let computer = computer_of(&repository).unwrap_or_default();
        let found = self.hub.with_known(computer, |known| {
            let mut worktrees = known.worktrees.iter();
            let found = worktrees
                .find(|one| one.repository == repository && one.name == worktree)
                .ok_or_else(|| "This worktree is no longer there.".to_owned())?;
            let asks = known
                .questions
                .iter()
                .any(|one| one.repository == repository && one.worktree == worktree);
            if let Some(why) = why_not_from_here(found, asks) {
                return Err(why);
            }
            let sessions = known.sessions.iter();
            Ok(sessions
                .filter(|one| one.repository == repository && one.worktree == worktree)
                .map(|one| SessionId::new(bare(one.id.as_str())))
                .collect::<Vec<_>>())
        });
        let close = found
            .unwrap_or_else(|| Err("This computer is no longer paired.".to_owned()))
            .map_err(Trouble::new)?;
        let client = self.hub.client(computer)?;
        // As the window does before it asks. What is found is read there.
        let leaks = client.look_for_leaks(LookForLeaks {
            repository: bare(&repository).to_owned(),
            name: worktree.clone(),
            push: false,
            env: Vec::new(),
        })?;
        if !leaks.found.is_empty() || !leaks.trouble.is_empty() {
            return Err(Trouble::new(
                "It may hold something that should not leave the computer: look at it there.",
            ));
        }
        Ok(client.merge_worktree(bare(&repository), &worktree, &head, &close, true)?)
    }

    /// Opens the terminal of a session.
    pub fn open(&self, session: String, watcher: Arc<dyn ScreenWatcher>) -> Arc<Screen> {
        Screen::open(&self.hub, &session, watcher)
    }

    /// Opens the conversation of a session ([`crate::SessionView::talks`]).
    pub fn talk(&self, session: String, watcher: Arc<dyn ScreenWatcher>) -> Arc<Talk> {
        Talk::open(&self.hub, &session, watcher)
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.hub.end();
        drop(self.link.lock().take());
    }
}
