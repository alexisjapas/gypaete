//! What there is to show, outside of a terminal: in plain records, already
//! in the words and the order it is shown in.

use std::collections::HashMap;

use gypaete_client::names::{Computer, computer_of};
use gypaete_client::{
    Question, RepositoryInfo, SessionInfo, Status, WorktreeInfo, program_name, worktree_label,
};

/// Everything there is to show outside of a terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Now {
    pub computers: Vec<ComputerView>,
    /// What waits for the user, what waits for longest first.
    pub waits: Vec<Wait>,
    /// In the order the computers keep them, those without a session too.
    pub projects: Vec<Project>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ComputerView {
    pub name: String,
    pub state: ComputerState,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ComputerState {
    Reaching,
    Connected {
        through_relay: bool,
    },
    /// What is shown of it is the last that was known.
    Away {
        why: String,
    },
}

/// Something that waits for the user.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Wait {
    /// An agent asks something, with its choices.
    Question { question: QuestionView },
    /// An agent cannot go on: a permission to give, a question in its
    /// terminal.
    Agent { session: SessionView },
    /// The work of a worktree is ready.
    Ready { ready: ReadyView },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Project {
    pub name: String,
    pub places: Vec<Place>,
}

/// A working tree, or the terminals that are in no repository.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Place {
    pub name: String,
    /// The computer it is on.
    pub computer: String,
    /// That computer answers now.
    pub reached: bool,
    pub sessions: Vec<SessionView>,
}

/// The state of a session, as a drawing tells it: the same as in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Mark {
    Program,
    Idle,
    Working,
    Waiting,
    /// Its agent ended its turn.
    Over,
    Ended,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SessionView {
    pub id: String,
    pub title: String,
    /// Such as `claude`; empty for a plain program.
    pub agent: String,
    /// Where it is: `gypaete › phone-client`.
    pub place: String,
    pub computer: String,
    /// Its agent runs without its terminal: what there is to open is its
    /// conversation.
    pub talks: bool,
    pub mark: Mark,
    /// What the agent said with its state.
    pub detail: String,
    /// In milliseconds since the Unix epoch; 0 when it is not known.
    pub since: u64,
    pub reached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct QuestionView {
    pub id: u64,
    pub title: String,
    pub context: String,
    pub place: String,
    pub computer: String,
    pub agent: String,
    /// The session that asks, if it is still there.
    pub session: Option<String>,
    pub queries: Vec<QueryView>,
    /// The name of what there is to read before answering; empty for
    /// nothing.
    pub document: String,
    pub since: u64,
    pub reached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct QueryView {
    pub text: String,
    pub why: String,
    pub choices: Vec<String>,
    pub recommended: Option<u32>,
}

/// What the user answers to a [`QueryView`].
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Answer {
    pub choice: Option<u32>,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Document {
    pub name: String,
    pub text: String,
}

/// The work of a worktree that is ready to be merged.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReadyView {
    /// The names to ask for the merge with.
    pub repository: String,
    pub worktree: String,
    /// The commit that is merged, which the user agrees to.
    pub head: String,
    pub place: String,
    pub computer: String,
    pub summary: String,
    pub for_you: String,
    pub how_to_see: String,
    pub could_go_wrong: String,
    pub not_done: String,
    /// Where its review is, in words; empty when it is not reviewed.
    pub review: String,
    /// What the reviewer says it does.
    pub reviewer_says: String,
    /// What the reviewer noted, and what it found missing, each in a
    /// sentence. Nothing of it blocks when it can be merged from here.
    pub reviewer_notes: Vec<String>,
    /// Why it cannot be merged from here; empty when it can.
    pub not_from_here: String,
    /// The session it was said from, if it is still there.
    pub session: Option<String>,
    pub since: u64,
    pub reached: bool,
}

/// What is known of a computer, named by it ([`gypaete_client::names`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Known {
    pub(crate) sessions: Vec<SessionInfo>,
    /// Those that are open.
    pub(crate) questions: Vec<Question>,
    pub(crate) repositories: Vec<RepositoryInfo>,
    pub(crate) worktrees: Vec<WorktreeInfo>,
}

/// A computer, as it is when it is shown.
pub(crate) struct Shown<'a> {
    pub(crate) computer: &'a Computer,
    pub(crate) state: ComputerState,
    pub(crate) known: &'a Known,
}

impl Shown<'_> {
    fn name(&self) -> String {
        self.computer.name().unwrap_or_default().to_owned()
    }

    fn is_reached(&self) -> bool {
        matches!(self.state, ComputerState::Connected { .. })
    }

    fn worktree(&self, repository: &str, name: &str) -> Option<&WorktreeInfo> {
        let mut worktrees = self.known.worktrees.iter();
        worktrees.find(|known| known.repository == repository && known.name == name)
    }

    /// Where something is: nothing for what is in no repository.
    fn place(&self, repository: &str, worktree: &str) -> String {
        let bare = gypaete_client::names::bare(repository);
        gypaete_client::place_label(bare, worktree, self.worktree(repository, worktree))
    }

    fn session(&self, session: &SessionInfo) -> SessionView {
        let title = [&session.name, &session.title]
            .into_iter()
            .map(|title| without_mark(title))
            .find(|title| !title.is_empty())
            .unwrap_or_else(|| program_name(session));
        SessionView {
            id: session.id.as_str().to_owned(),
            title: title.to_owned(),
            agent: session.agent.clone(),
            place: self.place(&session.repository, &session.worktree),
            computer: self.name(),
            talks: session.conversation,
            mark: mark(session),
            detail: session.status_detail.clone(),
            since: session.status_unix_ms,
            reached: self.is_reached(),
        }
    }

    fn has_session(&self, id: &gypaete_client::SessionId) -> bool {
        let mut sessions = self.known.sessions.iter();
        sessions.any(|session| session.id == *id && !session.stopped)
    }

    fn question(&self, question: &Question) -> QuestionView {
        let session = question.session.as_ref().filter(|id| self.has_session(id));
        QuestionView {
            id: question.id,
            title: question.title.clone(),
            context: question.context.clone(),
            place: self.place(&question.repository, &question.worktree),
            computer: self.name(),
            agent: question.agent.clone(),
            session: session.map(|id| id.as_str().to_owned()),
            queries: question
                .queries
                .iter()
                .map(|query| QueryView {
                    text: query.text.clone(),
                    why: query.why.clone(),
                    choices: query.choices.clone(),
                    recommended: query.recommended.and_then(|at| u32::try_from(at).ok()),
                })
                .collect(),
            document: question.document.clone(),
            since: question.asked_unix_ms,
            reached: self.is_reached(),
        }
    }

    fn ready(&self, worktree: &WorktreeInfo) -> Option<ReadyView> {
        let readiness = worktree.readiness.as_ref().filter(|it| it.ahead > 0)?;
        let verdict = readiness.review.as_ref().and_then(|it| it.verdict.as_ref());
        let asks = self.known.questions.iter().any(|question| {
            question.repository == worktree.repository && question.worktree == worktree.name
        });
        let session = readiness.session.as_ref().filter(|id| self.has_session(id));
        Some(ReadyView {
            repository: worktree.repository.clone(),
            worktree: worktree.name.clone(),
            head: worktree.head.clone(),
            place: self.place(&worktree.repository, &worktree.name),
            computer: self.name(),
            summary: readiness.summary.clone(),
            for_you: readiness.card.for_you.clone(),
            how_to_see: readiness.card.how_to_see.clone(),
            could_go_wrong: readiness.card.could_go_wrong.clone(),
            not_done: readiness.card.not_done.clone(),
            review: readiness
                .review
                .as_ref()
                .map(|review| review.in_words())
                .unwrap_or_default(),
            reviewer_says: verdict
                .map(|verdict| verdict.does.clone())
                .unwrap_or_default(),
            reviewer_notes: verdict.map(notes).unwrap_or_default(),
            not_from_here: why_not_from_here(worktree, asks).unwrap_or_default(),
            session: session.map(|id| id.as_str().to_owned()),
            since: readiness
                .review
                .as_ref()
                .map_or(0, |review| review.since_unix_ms),
            reached: self.is_reached(),
        })
    }
}

/// What a reviewer leaves to read besides what the change does.
fn notes(verdict: &gypaete_client::Verdict) -> Vec<String> {
    let missing = (!verdict.missing.is_empty()).then(|| format!("Missing: {}", verdict.missing));
    missing
        .into_iter()
        .chain(verdict.points.iter().map(|point| point.what.clone()))
        .collect()
}

/// Why a worktree that was said to be ready is not merged from a phone. It is
/// when there is nothing left to read or to decide: it was reviewed and
/// nothing blocks, its agent asks nothing, and it has all that the main
/// branch has.
pub(crate) fn why_not_from_here(worktree: &WorktreeInfo, asks: bool) -> Option<String> {
    let because = |why: &str| Some(why.to_owned());
    let readiness = worktree.readiness.as_ref()?;
    if worktree.by_pull_request {
        return because("It is merged by pull request: open it on the computer.");
    }
    if asks {
        return because("Its agent waits for an answer first.");
    }
    if !readiness.is_up_to_date() {
        return because("The main branch moved on since: merge it on the computer.");
    }
    const NOT_REVIEWED: &str = "Nobody reviewed it: read it on the computer.";
    let Some(review) = &readiness.review else {
        return because(NOT_REVIEWED);
    };
    let is_clear = review
        .verdict
        .as_ref()
        .is_some_and(|verdict| verdict.outcome == gypaete_client::Outcome::Clear);
    match &review.step {
        gypaete_client::ReviewStep::Over if is_clear && review.points_open() == 0 => None,
        gypaete_client::ReviewStep::Running | gypaete_client::ReviewStep::Returned => {
            because("Its review is not over.")
        }
        gypaete_client::ReviewStep::Void(_) => because(NOT_REVIEWED),
        _ => because("Its review leaves something to read: look at it on the computer."),
    }
}

/// The state of a session, as the window has it.
fn mark(session: &SessionInfo) -> Mark {
    if session.stopped {
        return Mark::Stopped;
    }
    if let Some(exit) = session.exit {
        return match exit.code {
            Some(0) => Mark::Ended,
            _ => Mark::Failed,
        };
    }
    match session.status {
        Status::None => Mark::Program,
        Status::Idle => Mark::Idle,
        Status::Working => Mark::Working,
        Status::Waiting => Mark::Waiting,
        Status::Done => Mark::Over,
    }
}

/// The title of a session without the sign its agent puts before it, which
/// changes all the time and says less than the mark.
fn without_mark(title: &str) -> &str {
    let rest = title.trim_start_matches(|character: char| {
        !character.is_alphanumeric()
            && !character.is_ascii_punctuation()
            && !character.is_whitespace()
    });
    if rest.len() == title.len() {
        title.trim()
    } else {
        rest.trim()
    }
}

impl Now {
    pub(crate) fn of(computers: &[Shown<'_>]) -> Self {
        let mut waits: Vec<(u64, Wait)> = Vec::new();
        for shown in computers {
            for question in &shown.known.questions {
                let question = shown.question(question);
                waits.push((question.since, Wait::Question { question }));
            }
            for session in &shown.known.sessions {
                if mark(session) == Mark::Waiting {
                    let session = shown.session(session);
                    waits.push((session.since, Wait::Agent { session }));
                }
            }
            for worktree in &shown.known.worktrees {
                if let Some(ready) = shown.ready(worktree) {
                    waits.push((ready.since, Wait::Ready { ready }));
                }
            }
        }
        // What an agent cannot go on without comes before what is done.
        waits.sort_by_key(|(since, wait)| (matches!(wait, Wait::Ready { .. }), *since));
        Self {
            computers: computers
                .iter()
                .map(|shown| ComputerView {
                    name: shown.name(),
                    state: shown.state.clone(),
                })
                .collect(),
            waits: waits.into_iter().map(|(_, wait)| wait).collect(),
            projects: projects(computers),
        }
    }
}

/// The projects with their working trees. A repository that is on several
/// computers is shown once: they have a first commit in common (ADR 0052).
fn projects(computers: &[Shown<'_>]) -> Vec<Project> {
    let mut projects: Vec<Project> = Vec::new();
    let mut by_commit: HashMap<&str, usize> = HashMap::new();
    let mut terminals = Vec::new();
    for shown in computers {
        for repository in &shown.known.repositories {
            let known = repository
                .first_commits
                .iter()
                .find_map(|commit| by_commit.get(commit.as_str()).copied());
            let at = known.unwrap_or_else(|| {
                projects.push(Project {
                    name: gypaete_client::names::bare(&repository.name).to_owned(),
                    places: Vec::new(),
                });
                projects.len() - 1
            });
            for commit in &repository.first_commits {
                by_commit.entry(commit).or_insert(at);
            }
            let worktrees = shown.known.worktrees.iter();
            let of_it = worktrees.filter(|worktree| worktree.repository == repository.name);
            projects[at].places.extend(of_it.map(|worktree| Place {
                name: worktree_label(&worktree.name, Some(worktree)),
                computer: shown.name(),
                reached: shown.is_reached(),
                sessions: sessions(shown, &worktree.repository, &worktree.name),
            }));
        }
        let outside = sessions(shown, &shown.computer.named(""), "");
        if !outside.is_empty() {
            terminals.push(Place {
                name: shown.name(),
                computer: shown.name(),
                reached: shown.is_reached(),
                sessions: outside,
            });
        }
    }
    if !terminals.is_empty() {
        projects.push(Project {
            name: "Terminals".to_owned(),
            places: terminals,
        });
    }
    projects
}

fn sessions(shown: &Shown<'_>, repository: &str, worktree: &str) -> Vec<SessionView> {
    let of_it = shown
        .known
        .sessions
        .iter()
        .filter(|session| session.repository == repository && session.worktree == worktree);
    of_it.map(|session| shown.session(session)).collect()
}

/// The computer a session is on, by the name it has here.
pub(crate) fn computer_of_session(id: &str) -> Option<&str> {
    computer_of(id)
}
