//! What there is to tell the user, once each: what is known of the
//! sessions, and what the user was told of them, by this icon or by a window
//! that had none. Kept when the program is run again in its own place, so
//! that nothing is told twice and what happened meanwhile is (ADR 0045).

use std::collections::{HashMap, HashSet};

use gypaete_client::names::computer_of;
use gypaete_client::{Known, Notice, Question, SessionId, SessionInfo, Status, Subject};
use gypaete_client::{asks, notices, notices_missed};

/// What there is to tell of each computer (ADR 0052). They are kept apart: a
/// computer that answers for the first time, or again, says nothing of what
/// was told of the others.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AllNews {
    here: News,
    others: HashMap<String, News>,
}

/// What a line starts with that is of another computer, before its name. A
/// line without it is of this one, as every line was before there were
/// others.
const ON: &str = "on";

impl AllNews {
    /// The news of a computer, `None` being this one.
    pub(crate) fn of(&mut self, computer: Option<&str>) -> &mut News {
        match computer {
            None => &mut self.here,
            Some(name) => self.others.entry(name.to_owned()).or_default(),
        }
    }

    /// Forgets the other computers but those that are to be kept.
    pub(crate) fn keep_computers(&mut self, to_keep: impl Fn(&str) -> bool) {
        self.others.retain(|name, _| to_keep(name));
    }

    /// A window told this to the user, while there was no icon.
    pub(crate) fn told_by_a_window(&mut self, session: SessionId, subject: Subject) {
        let computer = computer_of(session.as_str()).map(str::to_owned);
        self.of(computer.as_deref())
            .told_by_a_window(session, subject);
    }

    /// All of it, as lines of text.
    pub(crate) fn to_lines(&self) -> Vec<String> {
        let mut lines = self.here.to_lines();
        for (name, news) in &self.others {
            let theirs = news.to_lines().into_iter();
            lines.extend(theirs.map(|line| format!("{ON} {name} {line}")));
        }
        lines
    }

    /// Takes in one of the lines [`Self::to_lines`] wrote.
    pub(crate) fn take_line(&mut self, line: &str) {
        let elsewhere = line
            .strip_prefix(ON)
            .and_then(|rest| rest.strip_prefix(' '))
            .and_then(|rest| rest.split_once(' '));
        match elsewhere {
            Some((name, line)) => self.of(Some(name)).take_line(line),
            None => self.here.take_line(line),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct News {
    known: HashMap<SessionId, Followed>,
    /// The sessions were listed once: one that is not known since is new,
    /// and was not simply there before.
    listed: bool,
    /// The questions that were open. `None` until they were listed once:
    /// those are no news.
    asked: Option<HashSet<u64>>,
    told: HashSet<(SessionId, Subject)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Followed {
    known: Known,
    /// It is from a list the daemon gave, and nothing was reported since:
    /// what was reported before the list can still arrive.
    from_a_list: bool,
}

const LISTED: &str = "listed";
const ASKED: &str = "asked";
const SESSION: &str = "session";
const TOLD: &str = "told";
/// The word for [`Status::None`], which has none of its own.
const NO_STATUS: &str = "none";
/// Since when the review of the work of a session is over.
const REVIEW: &str = "review";

impl News {
    /// Takes in what the daemon reports of a session, and returns what there
    /// is to tell of it: nothing of one that is seen for the first time,
    /// since only what changes is news. `None` when the daemon said it
    /// before the list it gave, which is to be left.
    pub(crate) fn reported(&mut self, session: &SessionInfo) -> Option<Vec<Notice>> {
        let before = self.known.get(&session.id);
        if before
            .is_some_and(|before| before.from_a_list && session.status_unix_ms < before.known.since)
        {
            return None;
        }
        let news = before.map(|before| notices(&before.known, session));
        self.follow(session, false);
        Some(self.not_told_yet(news.unwrap_or_default()))
    }

    /// Takes in the sessions there are, after what happened to them was not
    /// followed for a while, and returns what there is to tell of that. The
    /// first list ever is what there was before: it is no news.
    pub(crate) fn listed(&mut self, sessions: &[SessionInfo]) -> Vec<Notice> {
        let started_since = self.listed.then(Known::default);
        let mut news = Vec::new();
        for session in sessions {
            let before = self.known.get(&session.id).map(|before| &before.known);
            if let Some(before) = before.or(started_since.as_ref()) {
                news.extend(notices_missed(before, session));
            }
            self.follow(session, true);
        }
        self.listed = true;
        self.known
            .retain(|known, _| sessions.iter().any(|session| session.id == *known));
        let news = self.not_told_yet(news);
        // Another daemon can give the number of a proposal again.
        self.told.retain(|(of, subject)| {
            sessions
                .iter()
                .any(|session| session.id == *of && subject.is_current(session))
        });
        news
    }

    /// Takes in the questions that are open, and returns what there is to
    /// tell of them: those that are new, of the sessions that are there.
    pub(crate) fn asked(
        &mut self,
        questions: &[Question],
        sessions: &[SessionInfo],
    ) -> Vec<Notice> {
        let open: HashSet<u64> = questions.iter().map(|question| question.id).collect();
        self.told.retain(|(_, subject)| match subject {
            Subject::Question(id) => open.contains(id),
            _ => true,
        });
        let Some(before) = self.asked.replace(open) else {
            return Vec::new();
        };
        let new = questions
            .iter()
            .filter(|question| !before.contains(&question.id));
        let news = new.filter_map(|question| {
            let from = question.session.as_ref()?;
            let session = sessions.iter().find(|session| session.id == *from)?;
            Some(asks(session, question))
        });
        let news = news.collect();
        self.not_told_yet(news)
    }

    pub(crate) fn removed(&mut self, session: &SessionId) {
        self.known.remove(session);
        self.told.retain(|(of, _)| of != session);
    }

    /// A window told this to the user, while there was no icon.
    pub(crate) fn told_by_a_window(&mut self, session: SessionId, subject: Subject) {
        self.is_new(session, subject);
    }

    fn follow(&mut self, session: &SessionInfo, from_a_list: bool) {
        let followed = Followed {
            known: Known::from(session),
            from_a_list,
        };
        self.known.insert(session.id.clone(), followed);
    }

    fn not_told_yet(&mut self, mut news: Vec<Notice>) -> Vec<Notice> {
        news.retain(|notice| self.is_new(notice.session.clone(), notice.subject.clone()));
        news
    }

    /// Notes that something is told. Tells whether it was not yet.
    fn is_new(&mut self, session: SessionId, subject: Subject) -> bool {
        // Of the status of a session, the last thing told is enough.
        if let Subject::Status(since) = subject {
            self.told.retain(|(of, told)| {
                *of != session || !matches!(told, Subject::Status(before) if *before < since)
            });
        }
        self.told.insert((session, subject))
    }

    /// All of it, as lines of text.
    pub(crate) fn to_lines(&self) -> Vec<String> {
        let known = self.known.iter().map(|(session, Followed { known, .. })| {
            let status = match known.status {
                Status::None => NO_STATUS,
                status => status.as_str(),
            };
            let mut line = format!("{SESSION} {session} {status} {}", known.since);
            for proposal in &known.proposals {
                line.push_str(&format!(" {proposal}"));
            }
            // After the numbers, where a tray before it stops reading.
            if let Some(since) = known.review {
                line.push_str(&format!(" {REVIEW} {since}"));
            }
            line
        });
        let told = self
            .told
            .iter()
            .map(|(session, subject)| format!("{TOLD} {session} {}", subject.to_words()));
        let listed = self.listed.then(|| LISTED.to_owned());
        let asked = self.asked.iter().map(|asked| {
            let mut line = ASKED.to_owned();
            for question in asked {
                line.push_str(&format!(" {question}"));
            }
            line
        });
        listed
            .into_iter()
            .chain(asked)
            .chain(known)
            .chain(told)
            .collect()
    }

    /// Takes in one of the lines [`Self::to_lines`] wrote. Any other is
    /// left: another build can write what this one does not know.
    pub(crate) fn take_line(&mut self, line: &str) {
        let mut words = line.split_whitespace();
        match words.next() {
            Some(LISTED) => self.listed = true,
            Some(ASKED) => {
                self.asked = Some(words.map_while(|word| word.parse().ok()).collect());
            }
            Some(SESSION) => {
                if let Some((session, known)) = known_from_words(&mut words) {
                    let followed = Followed {
                        known,
                        from_a_list: false,
                    };
                    self.known.insert(session, followed);
                }
            }
            Some(TOLD) => {
                if let Some(session) = words.next().map(SessionId::new)
                    && let Some(subject) = Subject::from_words(&mut words)
                {
                    self.told.insert((session, subject));
                }
            }
            _ => {}
        }
    }
}

fn known_from_words<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<(SessionId, Known)> {
    let session = SessionId::new(words.next()?);
    let status = match words.next()? {
        NO_STATUS => Status::None,
        word => [Status::Idle, Status::Working, Status::Waiting, Status::Done]
            .into_iter()
            .find(|status| status.as_str() == word)?,
    };
    let since = words.next()?.parse().ok()?;
    let mut proposals = Vec::new();
    let mut review = None;
    while let Some(word) = words.next() {
        match word.parse() {
            Ok(proposal) => proposals.push(proposal),
            Err(_) if word == REVIEW => review = words.next().and_then(|since| since.parse().ok()),
            Err(_) => break,
        }
    }
    let known = Known {
        status,
        since,
        proposals,
        review,
    };
    Some((session, known))
}

#[cfg(test)]
mod tests {
    use gypaete_client::Proposal;
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, status: Status, since: u64) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: format!("s{id}"),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/work".to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
            agent: "claude".to_owned(),
            status,
            status_detail: String::new(),
            status_unix_ms: since,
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

    fn proposing(id: u64, session: SessionInfo) -> SessionInfo {
        SessionInfo {
            proposals: vec![Proposal {
                id,
                ..Proposal::default()
            }],
            ..session
        }
    }

    fn titles(news: Vec<Notice>) -> Vec<String> {
        news.iter().map(|notice| notice.title("")).collect()
    }

    /// The icon run again in its own place, as another process.
    fn run_again(news: &News) -> News {
        let mut again = News::default();
        for line in news.to_lines() {
            again.take_line(&line);
        }
        again
    }

    #[test]
    fn each_computer_has_news_of_its_own() {
        let mut news = AllNews::default();
        news.of(None).listed(&[session("1", Status::Working, 10)]);
        // What another one has when it first answers is no news.
        let there = |status, since| session("desktop/1", status, since);
        let desktop = Some("desktop");
        let first = news.of(desktop).listed(&[there(Status::Waiting, 5)]);
        assert!(first.is_empty());
        news.of(desktop).asked(&[], &[]);

        // Run again, and that computer does not answer for a while: what
        // happened there meanwhile is told once it does, and once only.
        let mut again = AllNews::default();
        for line in news.to_lines() {
            again.take_line(&line);
        }
        assert_eq!(again.to_lines(), news.to_lines());
        assert!(
            again
                .of(desktop)
                .listed(&[there(Status::Waiting, 5)])
                .is_empty()
        );
        let done = [there(Status::Done, 30)];
        assert_eq!(
            titles(again.of(desktop).listed(&done)),
            ["sdesktop/1 on desktop is done"]
        );
        assert!(again.of(desktop).listed(&done).is_empty());
        // Nothing of it touched this computer, whose session has the same
        // number.
        assert_eq!(again.of(None).to_lines(), news.of(None).to_lines());

        again.told_by_a_window(SessionId::new("desktop/1"), Subject::Status(40));
        assert!(
            again
                .of(desktop)
                .listed(&[there(Status::Done, 40)])
                .is_empty()
        );
        again.keep_computers(|name| name != "desktop");
        assert!(!again.to_lines().iter().any(|line| line.contains("desktop")));
    }

    #[test]
    fn what_was_there_before_the_first_icon_is_no_news() {
        let mut news = News::default();
        let waiting = session("1", Status::Waiting, 10);
        assert!(news.listed(std::slice::from_ref(&waiting)).is_empty());
        assert_eq!(news.reported(&waiting), Some(Vec::new()));
        // A session that appears is not either, and what it does then is.
        let working = session("2", Status::Working, 20);
        assert_eq!(news.reported(&working), Some(Vec::new()));
        let done = news.reported(&session("2", Status::Done, 30));
        assert_eq!(titles(done.expect("taken in")), ["s2 is done"]);
    }

    #[test]
    fn an_icon_that_is_run_again_repeats_nothing_and_misses_nothing() {
        let mut news = News::default();
        news.listed(&[
            session("1", Status::Working, 10),
            session("2", Status::Working, 10),
            session("3", Status::Waiting, 10),
            session("4", Status::None, 0),
        ]);
        let told = news.reported(&session("1", Status::Waiting, 20));
        assert_eq!(titles(told.expect("taken in")), ["s1 is waiting for you"]);

        let mut news = run_again(&news);
        let after = [
            // Told already.
            session("1", Status::Waiting, 20),
            // It ended its turn meanwhile.
            session("2", Status::Done, 30),
            // It was answered, and waits again.
            session("3", Status::Waiting, 40),
            session("4", Status::None, 0),
            // Started meanwhile, and waits already.
            session("5", Status::Waiting, 50),
        ];
        let told = titles(news.listed(&after));
        assert_eq!(
            told,
            [
                "s2 is done",
                "s3 is waiting for you",
                "s5 is waiting for you"
            ]
        );
        // Neither again, nor once the daemon is replaced too.
        assert!(run_again(&news).listed(&after).is_empty());
        assert!(news.listed(&after).is_empty());
    }

    #[test]
    fn a_review_that_was_told_is_not_told_again_by_an_icon_run_again() {
        use gypaete_client::{ReviewNews, SessionReview};
        let reviewed = |over| SessionInfo {
            review: Some(SessionReview::Author(ReviewNews {
                over,
                since_unix_ms: 40,
                words: "reviewed · 2 points open".to_owned(),
            })),
            ..proposing(7, session("1", Status::Done, 30))
        };
        let mut news = News::default();
        news.listed(&[proposing(7, session("1", Status::Working, 10))]);
        assert_eq!(news.reported(&reviewed(false)), Some(Vec::new()));
        let told = news.reported(&reviewed(true)).expect("taken in");
        assert_eq!(titles(told), ["s1 was reviewed"]);
        let mut again = run_again(&news);
        assert!(again.listed(&[reviewed(true)]).is_empty());
        // What came after the review is still read.
        assert!(
            run_again(&news)
                .to_lines()
                .iter()
                .any(|line| line.ends_with(" 7 review 40"))
        );
    }

    #[test]
    fn what_a_window_told_is_not_told_again() {
        let mut news = News::default();
        news.listed(&[session("1", Status::Working, 10)]);
        let mut news = run_again(&news);
        news.told_by_a_window(SessionId::new("1"), Subject::Status(20));
        news.told_by_a_window(SessionId::new("1"), Subject::Proposal(7));
        let done = proposing(7, session("1", Status::Done, 20));
        assert!(news.listed(std::slice::from_ref(&done)).is_empty());

        // Also when it is reported after the window said so.
        news.told_by_a_window(SessionId::new("1"), Subject::Status(40));
        assert!(news.reported(&session("1", Status::Working, 30)).is_some());
        let waits = news.reported(&session("1", Status::Waiting, 40));
        assert_eq!(waits, Some(Vec::new()));
        // What comes next is news again.
        assert!(news.reported(&session("1", Status::Working, 50)).is_some());
        let done = news.reported(&session("1", Status::Done, 60));
        assert_eq!(titles(done.expect("taken in")), ["s1 is done"]);
    }

    #[test]
    fn each_question_is_told_once_while_it_is_open() {
        let question = |id: u64, session: Option<&str>| Question {
            id,
            session: session.map(SessionId::new),
            title: format!("Question {id}"),
            ..Question::default()
        };
        let there = [session("1", Status::Done, 10)];
        let bodies = |news: Vec<Notice>| {
            let bodies = news.into_iter().map(|notice| notice.body);
            bodies.collect::<Vec<_>>()
        };
        let mut news = News::default();
        news.listed(&there);
        let mut open = vec![question(1, Some("1"))];
        assert!(news.asked(&open, &there).is_empty(), "it was there before");
        open.push(question(2, Some("1")));
        assert_eq!(bodies(news.asked(&open, &there)), ["Question 2"]);

        // Run again: one that a window told meanwhile, one that nobody did,
        // and one from a session that is gone.
        let mut news = run_again(&news);
        news.told_by_a_window(SessionId::new("1"), Subject::Question(3));
        open.extend([
            question(3, Some("1")),
            question(4, Some("1")),
            question(5, Some("9")),
            question(6, None),
        ]);
        assert!(news.listed(&there).is_empty());
        assert_eq!(bodies(news.asked(&open, &there)), ["Question 4"]);
        assert!(news.asked(&open, &there).is_empty());
    }

    #[test]
    fn what_was_reported_before_the_list_is_left() {
        let mut news = News::default();
        news.listed(&[session("1", Status::Working, 10)]);
        let told = news.listed(&[session("1", Status::Done, 30)]);
        assert_eq!(titles(told), ["s1 is done"]);
        // On its way while the list was asked for.
        assert_eq!(news.reported(&session("1", Status::Working, 20)), None);
        let done = news.reported(&session("1", Status::Done, 30));
        assert_eq!(done, Some(Vec::new()));
        // From then on the clock is not looked at: it can be set back.
        assert!(news.reported(&session("1", Status::Working, 5)).is_some());
        let done = news.reported(&session("1", Status::Done, 6));
        assert_eq!(titles(done.expect("taken in")), ["s1 is done"]);
    }

    #[test]
    fn a_number_that_another_daemon_gives_again_is_another_proposal() {
        let mut news = News::default();
        let working = || session("1", Status::Working, 10);
        news.listed(&[working()]);
        let told = news.reported(&proposing(1, working()));
        assert_eq!(told.expect("taken in").len(), 1);
        // The proposals of a daemon end with it.
        assert!(news.listed(&[working()]).is_empty());
        let told = news.reported(&proposing(1, working()));
        assert_eq!(
            titles(told.expect("taken in")),
            ["s1 proposes a new session"]
        );
    }

    #[test]
    fn all_of_it_is_kept_and_what_is_not_known_is_left() {
        let mut news = News::default();
        assert_eq!(run_again(&news), news);
        news.listed(&[]);
        for session in [
            session("1", Status::None, 0),
            proposing(3, session("2", Status::Waiting, 10)),
        ] {
            news.reported(&session);
        }
        news.told_by_a_window(SessionId::new("2"), Subject::Proposal(3));
        news.asked(&[], &[]);
        let mut again = run_again(&news);
        assert_eq!(again, news);
        for line in ["", "session", "session 9 dancing 3", "told 9", "dance 3"] {
            again.take_line(line);
        }
        assert_eq!(again, news);
        news.removed(&SessionId::new("2"));
        assert!(!news.to_lines().iter().any(|line| line.contains(" 2 ")));
    }
}
