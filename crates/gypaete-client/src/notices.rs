//! What is worth telling a user who is not looking at a session, and until
//! when. Whoever tells it goes by the same rules: the icon of the
//! notification area, or a window when no icon does (ADR 0045).

use std::path::Path;

use gypaete_proto::local::MERGING_FOLDER;
use gypaete_proto::{Question, SessionId, SessionInfo, Status, WorktreeInfo};

use crate::names::computer_of;

/// What a notice of a session is about. Two of the same session about the
/// same thing are the same news.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    /// Its agent waits for the user or is done, since this time, in
    /// milliseconds since the Unix epoch.
    Status(u64),
    /// Its agent proposes to start a session: the number of the proposal.
    Proposal(u64),
    /// Its agent asks the user something: the number of the question.
    Question(u64),
    /// The review of its work is over, since this time (ADR 0058).
    Review(u64),
}

const STATUS: &str = "status";
const PROPOSAL: &str = "proposal";
const QUESTION: &str = "question";
const REVIEW: &str = "review";

impl Subject {
    /// Whether what was told is still so, by what is known of its session.
    /// Once it is not, there is nothing left to answer or to look at. A
    /// question is not for the session to tell: it stays open when the
    /// session stops.
    pub fn is_current(&self, session: &SessionInfo) -> bool {
        let is_over = session.stopped || session.exit.is_some();
        match self {
            Self::Status(_) => !is_over && asks_for_the_user(session.status),
            Self::Proposal(id) => !is_over && session.proposals.iter().any(|known| known.id == *id),
            Self::Question(_) => true,
            Self::Review(since) => review_over(session) == Some(*since) && !session.stopped,
        }
    }

    /// The subject as two words of a line of text.
    pub fn to_words(&self) -> String {
        match self {
            Self::Status(since) => format!("{STATUS} {since}"),
            Self::Proposal(id) => format!("{PROPOSAL} {id}"),
            Self::Question(id) => format!("{QUESTION} {id}"),
            Self::Review(since) => format!("{REVIEW} {since}"),
        }
    }

    /// Reads what [`Self::to_words`] wrote; `None` for anything else.
    pub fn from_words<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<Self> {
        let kind = words.next()?;
        let number = words.next()?.parse().ok()?;
        match kind {
            STATUS => Some(Self::Status(number)),
            PROPOSAL => Some(Self::Proposal(number)),
            QUESTION => Some(Self::Question(number)),
            REVIEW => Some(Self::Review(number)),
            _ => None,
        }
    }
}

fn asks_for_the_user(status: Status) -> bool {
    matches!(status, Status::Waiting | Status::Done)
}

/// Since when the review of the work of a session is over, if it is.
fn review_over(session: &SessionInfo) -> Option<u64> {
    session
        .review_news()
        .filter(|news| news.over)
        .map(|news| news.since_unix_ms)
}

/// What was known of a session, to tell what is news of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub status: Status,
    /// When the status or its detail changed: [`SessionInfo::status_unix_ms`].
    pub since: u64,
    /// The numbers of its proposals.
    pub proposals: Vec<u64>,
    /// Since when the review of its work is over, if it is.
    pub review: Option<u64>,
}

impl From<&SessionInfo> for Known {
    fn from(session: &SessionInfo) -> Self {
        Self {
            status: session.status,
            since: session.status_unix_ms,
            proposals: session.proposals.iter().map(|known| known.id).collect(),
            review: review_over(session),
        }
    }
}

/// Something worth telling a user who is not looking at the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub session: SessionId,
    pub subject: Subject,
    /// What the agent said with it.
    pub body: String,
    who: String,
    what: &'static str,
}

impl Notice {
    /// The notice in one line. `place` is where the session is, as the list
    /// of the window calls it, or nothing for one that is in no repository.
    /// One of another computer says which, as the session is named by it.
    pub fn title(&self, place: &str) -> String {
        let Self { who, what, .. } = self;
        let mut title = who.clone();
        if !place.is_empty() {
            title.push_str(&format!(" in {place}"));
        }
        if let Some(computer) = computer_of(self.session.as_str()) {
            title.push_str(&format!(" on {computer}"));
        }
        format!("{title} {what}")
    }

    /// The same when something that was asked there waits for the user
    /// ([`waits_for_an_answer`]): what is done or reviewed is not to be taken
    /// for something that only has to be merged.
    pub fn but_waits(mut self) -> Self {
        self.what = match (&self.subject, self.what) {
            (Subject::Status(_), IS_DONE) => "is done, but waits for your answer",
            (Subject::Review(_), _) => "was reviewed, but waits for your answer",
            (_, what) => what,
        };
        self
    }
}

const IS_DONE: &str = "is done";

/// Whether one of these questions is open and was asked by the agent of a
/// session, or by another one of its worktree, be it closed since.
pub fn waits_for_an_answer<'a>(
    session: &SessionInfo,
    questions: impl IntoIterator<Item = &'a Question>,
) -> bool {
    questions.into_iter().any(|question| {
        let is_there = !session.worktree.is_empty()
            && question.worktree == session.worktree
            && question.repository == session.repository;
        question.is_open() && (is_there || question.session.as_ref() == Some(&session.id))
    })
}

/// What to tell the user of a session that went from `before` to `after`:
/// that its agent started waiting for them, finished its turn, or proposes
/// to start a session.
pub fn notices(before: &Known, after: &SessionInfo) -> Vec<Notice> {
    news(before, after, |before| {
        before.status != after.status
            && match after.status {
                Status::Waiting => true,
                // An agent that was doing something has finished; one that
                // goes from idle to done was never seen at work.
                Status::Done => matches!(before.status, Status::Working | Status::Waiting),
                _ => false,
            }
    })
}

/// The same when what happened between `before` and `after` was not
/// followed: an agent that waits since another moment waits for something
/// else, and one that is done since another moment worked meanwhile.
pub fn notices_missed(before: &Known, after: &SessionInfo) -> Vec<Notice> {
    news(before, after, |before| {
        asks_for_the_user(after.status) && before.since != after.status_unix_ms
    })
}

fn news(
    before: &Known,
    after: &SessionInfo,
    status_is_news: impl FnOnce(&Known) -> bool,
) -> Vec<Notice> {
    let notice = |subject, what, body: &str| Notice {
        session: after.id.clone(),
        subject,
        body: body.to_owned(),
        who: who(after),
        what,
    };
    let mut news: Vec<Notice> = after
        .proposals
        .iter()
        .filter(|proposal| !before.proposals.contains(&proposal.id))
        .map(|proposal| {
            notice(
                Subject::Proposal(proposal.id),
                "proposes a new session",
                &proposal.summary,
            )
        })
        .collect();
    // The user hears of work that is reviewed once its review is over, and
    // that is when they are told of it. What a reviewer does is its review.
    let review = after.review_news();
    let reviewed = review_over(after).filter(|since| before.review != Some(*since));
    if let (Some(since), Some(review)) = (reviewed, review) {
        news.push(notice(
            Subject::Review(since),
            "was reviewed",
            &review.words,
        ));
    }
    let held = after.is_reviewer()
        || reviewed.is_some()
        || after.status == Status::Done && review.is_some_and(|review| !review.over);
    if !held && status_is_news(before) {
        let what = match after.status {
            Status::Waiting => "is waiting for you",
            _ => IS_DONE,
        };
        news.push(notice(
            Subject::Status(after.status_unix_ms),
            what,
            &after.status_detail,
        ));
    }
    news.retain(|notice| notice.subject.is_current(after));
    news
}

/// What to tell the user when the agent of a session asks them something.
pub fn asks(session: &SessionInfo, question: &Question) -> Notice {
    Notice {
        session: session.id.clone(),
        subject: Subject::Question(question.id),
        body: question.title.clone(),
        who: who(session),
        what: "asks you",
    }
}

/// What to call a session in a sentence. The title a program sets changes
/// with what it does: the name the user chose comes first, then the agent,
/// then the program.
fn who(session: &SessionInfo) -> String {
    [
        session.name.as_str(),
        session.agent.as_str(),
        program_name(session),
    ]
    .into_iter()
    .find(|who| !who.is_empty())
    .unwrap_or("A program")
    .to_owned()
}

/// The program of a session, by the name of its file: an agent is started
/// from where it was found, which says nothing to who reads its name.
pub fn program_name(session: &SessionInfo) -> &str {
    Path::new(&session.program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&session.program)
}

/// What a working tree is called: the branch it has checked out, which is
/// what tells it from the others of its repository. On no branch, or when
/// the daemon did not say, the name of the worktree. `name` is that name,
/// empty for the main working tree.
pub fn worktree_label(name: &str, worktree: Option<&WorktreeInfo>) -> String {
    if let Some(together) = worktree.and_then(|worktree| worktree.together.as_ref()) {
        let base = match together.base.as_str() {
            "" => "main",
            base => base,
        };
        return format!("Merging into {base}");
    }
    // A question that was asked there outlives the merge.
    if name == MERGING_FOLDER {
        return "worktrees merged together".to_owned();
    }
    let is_main = name.is_empty();
    match worktree {
        Some(worktree) if !worktree.branch.is_empty() => worktree.branch.clone(),
        // What it has checked out is not known.
        Some(worktree) if worktree.missing && is_main => "main working tree".to_owned(),
        Some(_) if is_main => "(no branch)".to_owned(),
        None if is_main => "main working tree".to_owned(),
        _ => name.to_owned(),
    }
}

/// Where a session is, for [`Notice::title`]: its repository, then what its
/// working tree is called. Nothing for one that is in no repository.
pub fn place_label(repository: &str, name: &str, worktree: Option<&WorktreeInfo>) -> String {
    if repository.is_empty() {
        return String::new();
    }
    format!("{repository} › {}", worktree_label(name, worktree))
}

#[cfg(test)]
mod tests {
    use gypaete_proto::{Exit, Proposal, QuestionStep};
    use gypaete_term::GridSize;

    use super::*;

    fn session(status: Status, detail: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new("3"),
            name: String::new(),
            program: "/usr/bin/claude".to_owned(),
            args: Vec::new(),
            cwd: "/work".to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: "✳ Review the parser".to_owned(),
            exit: None,
            pid: 0,
            agent: "claude".to_owned(),
            status,
            status_detail: detail.to_owned(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    fn at(status: Status, since: u64) -> SessionInfo {
        SessionInfo {
            status_unix_ms: since,
            ..session(status, "")
        }
    }

    fn proposing(status: Status, ids: &[u64]) -> SessionInfo {
        SessionInfo {
            proposals: ids
                .iter()
                .map(|id| Proposal {
                    id: *id,
                    summary: format!("Task {id}"),
                    ..Proposal::default()
                })
                .collect(),
            ..session(status, "")
        }
    }

    /// The titles and the bodies of what is told.
    fn told(before: &SessionInfo, after: &SessionInfo) -> Vec<(String, String)> {
        notices(&Known::from(before), after)
            .into_iter()
            .map(|notice| (notice.title(""), notice.body))
            .collect()
    }

    #[test]
    fn the_user_is_told_when_an_agent_waits_or_finishes() {
        let told = |before, after, detail| told(&session(before, ""), &session(after, detail));
        let one = |title: &str, body: &str| vec![(title.to_owned(), body.to_owned())];
        assert_eq!(
            told(Status::Working, Status::Waiting, "Bash: Run the tests"),
            one("claude is waiting for you", "Bash: Run the tests")
        );
        assert_eq!(
            told(Status::Working, Status::Done, "All tests pass."),
            one("claude is done", "All tests pass.")
        );
        assert_eq!(told(Status::Waiting, Status::Done, "").len(), 1);
        // A turn that left tasks in the background is no end to tell.
        assert!(told(Status::Working, Status::Working, "in background: Build it").is_empty());
        // Even one that was done and wakes up to ask something.
        assert_eq!(told(Status::Done, Status::Waiting, "").len(), 1);

        // What is not news: work that starts or goes on, an agent that was
        // never seen at work, the same state again.
        for (before, after) in [
            (Status::None, Status::Idle),
            (Status::Idle, Status::Working),
            (Status::Waiting, Status::Working),
            (Status::Done, Status::Working),
            (Status::Idle, Status::Done),
            (Status::None, Status::Done),
            (Status::Waiting, Status::Waiting),
            (Status::Done, Status::Done),
            (Status::Working, Status::None),
        ] {
            let told = told(before, after, "x");
            assert!(told.is_empty(), "{before:?} to {after:?}: {told:?}");
        }
    }

    #[test]
    fn what_was_missed_is_told_by_when_it_happened() {
        let missed = |before: &SessionInfo, after: &SessionInfo| {
            notices_missed(&Known::from(before), after).len()
        };
        let working = at(Status::Working, 10);
        assert_eq!(missed(&working, &at(Status::Waiting, 20)), 1);
        assert_eq!(missed(&working, &at(Status::Done, 20)), 1);
        assert_eq!(missed(&working, &at(Status::Working, 20)), 0);
        // It was answered, and waits or is done again.
        assert_eq!(
            missed(&at(Status::Waiting, 10), &at(Status::Waiting, 20)),
            1
        );
        assert_eq!(missed(&at(Status::Done, 10), &at(Status::Done, 20)), 1);
        assert_eq!(missed(&at(Status::Idle, 10), &at(Status::Done, 20)), 1);
        // Nothing happened.
        assert_eq!(
            missed(&at(Status::Waiting, 10), &at(Status::Waiting, 10)),
            0
        );
        assert_eq!(missed(&at(Status::Done, 10), &at(Status::Done, 10)), 0);
    }

    #[test]
    fn work_that_is_reviewed_is_told_once_its_review_is_over() {
        use gypaete_proto::{ReviewNews, SessionReview};
        let author = |status, over, since| SessionInfo {
            review: Some(SessionReview::Author(ReviewNews {
                over,
                since_unix_ms: since,
                words: if over {
                    "reviewed · nothing blocks"
                } else {
                    ""
                }
                .to_owned(),
            })),
            ..session(status, "Ready.")
        };
        let one = |title: &str, body: &str| vec![(title.to_owned(), body.to_owned())];
        // Its author is done, and its reviewer reads: not yet.
        let reading = author(Status::Done, false, 10);
        assert!(told(&session(Status::Working, ""), &reading).is_empty());
        // But an author that waits for the user does.
        assert_eq!(
            told(
                &session(Status::Working, ""),
                &author(Status::Waiting, false, 10)
            )
            .len(),
            1
        );
        // Once it is over, once.
        let over = author(Status::Done, true, 20);
        assert_eq!(
            told(&reading, &over),
            one("claude was reviewed", "reviewed · nothing blocks")
        );
        assert!(told(&over, &over).is_empty());
        // When the author ends the turn that ends it, it is said once too.
        assert_eq!(
            told(&author(Status::Working, false, 10), &over),
            one("claude was reviewed", "reviewed · nothing blocks")
        );
        assert!(Subject::Review(20).is_current(&over));
        assert!(!Subject::Review(10).is_current(&over));
        assert_eq!(
            Subject::from_words(&mut Subject::Review(20).to_words().split(' ')),
            Some(Subject::Review(20))
        );
        // What a reviewer does is not news.
        let reviewer = SessionInfo {
            review: Some(SessionReview::Reviewer),
            ..session(Status::Done, "")
        };
        assert!(told(&session(Status::Working, ""), &reviewer).is_empty());
    }

    #[test]
    fn a_session_that_ended_or_stopped_is_not_news() {
        let exited = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..session(Status::Done, "")
        };
        assert!(told(&session(Status::Working, ""), &exited).is_empty());
        let stopped = SessionInfo {
            stopped: true,
            ..session(Status::Waiting, "")
        };
        assert!(told(&session(Status::Working, ""), &stopped).is_empty());
        assert!(!Subject::Status(0).is_current(&exited));
        assert!(!Subject::Status(0).is_current(&stopped));
    }

    #[test]
    fn each_proposal_is_told_once() {
        let [none, one, two] = [&[][..], &[7], &[7, 8]].map(|ids| proposing(Status::Working, ids));
        let told = |before, after| {
            let told = told(before, after).into_iter();
            told.map(|(_, body)| body).collect::<Vec<_>>()
        };
        assert_eq!(told(&none, &one), ["Task 7"]);
        assert_eq!(told(&one, &two), ["Task 8"]);
        assert_eq!(told(&none, &two), ["Task 7", "Task 8"]);
        assert!(told(&one, &one).is_empty());
        // One that was answered is no news.
        assert!(told(&two, &one).is_empty());
        // One that comes with the end of the turn hides neither.
        let done = proposing(Status::Done, &[7]);
        assert_eq!(told(&none, &done), ["Task 7", ""]);

        assert!(Subject::Proposal(8).is_current(&two));
        assert!(!Subject::Proposal(8).is_current(&one));
    }

    #[test]
    fn a_question_is_told_and_outlives_its_session() {
        let question = Question {
            id: 7,
            title: "Which color?".to_owned(),
            ..Question::default()
        };
        let stopped = SessionInfo {
            stopped: true,
            ..session(Status::Done, "")
        };
        let notice = asks(&stopped, &question);
        assert_eq!(notice.title("app › main"), "claude in app › main asks you");
        assert_eq!(notice.body, "Which color?");
        assert!(notice.subject.is_current(&stopped));
    }

    #[test]
    fn what_is_done_says_that_it_waits_for_an_answer() {
        let here = |id: &str, worktree: &str| SessionInfo {
            id: SessionId::new(id),
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            ..session(Status::Done, "Ready.")
        };
        let question = |step| Question {
            session: Some(SessionId::new("3")),
            repository: "app".to_owned(),
            worktree: "fix".to_owned(),
            step,
            ..Question::default()
        };
        let open = [question(QuestionStep::Open)];
        assert!(waits_for_an_answer(&here("3", "fix"), &open));
        // The session that asked was closed.
        assert!(waits_for_an_answer(&here("4", "fix"), &open));
        assert!(!waits_for_an_answer(&here("4", "other"), &open));
        let answered = [question(QuestionStep::Taken)];
        assert!(!waits_for_an_answer(&here("3", "fix"), &answered));
        // The main working tree is where several agents have nothing to do
        // with each other.
        let in_main = [Question {
            worktree: String::new(),
            ..question(QuestionStep::Open)
        }];
        assert!(!waits_for_an_answer(&here("4", ""), &in_main));

        let told = |after: &SessionInfo| {
            let news = notices(&Known::from(&session(Status::Working, "")), after);
            let first = news.into_iter().next().expect("news");
            first.but_waits().title("app › fix")
        };
        assert_eq!(
            told(&here("3", "fix")),
            "claude in app › fix is done, but waits for your answer"
        );
        // One that cannot go on says so already.
        assert_eq!(
            told(&session(Status::Waiting, "")),
            "claude in app › fix is waiting for you"
        );
    }

    #[test]
    fn what_was_told_is_over_once_the_agent_goes_on() {
        let subject = Subject::Status(10);
        for (status, current) in [
            (Status::Waiting, true),
            (Status::Done, true),
            (Status::Working, false),
            (Status::Idle, false),
            (Status::None, false),
        ] {
            assert_eq!(subject.is_current(&at(status, 10)), current, "{status:?}");
        }
    }

    #[test]
    fn a_notice_names_the_session_the_way_the_user_does() {
        let working = Known::from(&session(Status::Working, ""));
        let title = |session: &SessionInfo, place: &str| {
            let news = notices(&working, session);
            news.first().expect("news").title(place)
        };
        let named = SessionInfo {
            name: "api".to_owned(),
            ..session(Status::Waiting, "")
        };
        assert_eq!(title(&named, ""), "api is waiting for you");
        // Where it is tells it from the others that have the same name.
        assert_eq!(
            title(&session(Status::Waiting, ""), "app › fix/scroll"),
            "claude in app › fix/scroll is waiting for you"
        );
        // Without an agent, the program, by the name of its file.
        let plain = SessionInfo {
            agent: String::new(),
            ..session(Status::Waiting, "")
        };
        assert_eq!(title(&plain, ""), "claude is waiting for you");
        let nameless = SessionInfo {
            program: String::new(),
            ..plain
        };
        assert_eq!(
            title(&nameless, "app › main"),
            "A program in app › main is waiting for you"
        );
    }

    #[test]
    fn a_place_is_called_by_its_branch() {
        let on = |branch: &str, missing| WorktreeInfo {
            branch: branch.to_owned(),
            missing,
            ..WorktreeInfo::default()
        };
        let label = |name, worktree: Option<&WorktreeInfo>| place_label("app", name, worktree);
        assert_eq!(
            label("fix", Some(&on("fix/scroll", false))),
            "app › fix/scroll"
        );
        assert_eq!(label("fix", Some(&on("", false))), "app › fix");
        assert_eq!(label("fix", None), "app › fix");
        assert_eq!(label("", Some(&on("", false))), "app › (no branch)");
        assert_eq!(label("", Some(&on("", true))), "app › main working tree");
        assert_eq!(label("", None), "app › main working tree");
        assert_eq!(place_label("", "", None), "");
    }

    #[test]
    fn a_subject_is_two_words() {
        for subject in [
            Subject::Status(1_700_000),
            Subject::Proposal(7),
            Subject::Question(3),
        ] {
            let words = subject.to_words();
            let read = Subject::from_words(&mut words.split_whitespace());
            assert_eq!(read, Some(subject), "{words:?}");
        }
        for unknown in ["", "status", "status x", "wish 3"] {
            let read = Subject::from_words(&mut unknown.split_whitespace());
            assert_eq!(read, None, "{unknown:?}");
        }
    }
}
