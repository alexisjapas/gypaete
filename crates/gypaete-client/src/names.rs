//! What a client that follows several computers calls what each one tells
//! (ADR 0052): the window and the icon of the notification area name it the
//! same way, since they speak of the same sessions to each other.
//!
//! Each daemon numbers its sessions, questions and proposals as it does.
//! A client names what another computer tells by that computer as well:
//! a name `n` of the daemon of `desktop` is `desktop/n`, a session as a
//! repository, and a number has the mark of its computer in its highest
//! bits. A daemon never puts a `/` in a name: a repository is named with
//! letters, digits, `.`, `_` and `-`, a session by a plain identifier, a
//! worktree by a directory. So what has no computer in its name is of this
//! computer, in memory as in the files of the clients, where what was kept
//! before still reads the same.

use std::sync::Arc;

use gypaete_proto::{
    QuestionList, QuestionStep, RepositoryInfo, SessionId, SessionInfo, WorktreeInfo,
};

/// What parts the name of a computer from a name its daemon gives.
const SEPARATOR: char = '/';

/// Where the mark of a computer is in a number: the daemons give numbers
/// far below, counted from 1 or from the time in milliseconds.
const MARK_SHIFT: u32 = 48;

/// The computer something is on: this one, or a paired
/// one, by its name and the mark of its numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Computer(Option<Paired>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Paired {
    name: Arc<str>,
    mark: u16,
}

impl Computer {
    /// This computer.
    pub fn here() -> Self {
        Self(None)
    }

    /// The paired computer called `name`, whose numbers have `mark`, which
    /// is not 0.
    pub fn paired(name: &str, mark: u16) -> Self {
        debug_assert_ne!(mark, 0);
        Self(Some(Paired {
            name: name.into(),
            mark,
        }))
    }

    /// Its name; `None` for this computer, which has none to give.
    pub fn name(&self) -> Option<&str> {
        self.0.as_ref().map(|paired| &*paired.name)
    }

    pub fn is_here(&self) -> bool {
        self.0.is_none()
    }

    pub fn mark(&self) -> u16 {
        self.0.as_ref().map_or(0, |paired| paired.mark)
    }

    /// What a client calls `name`, as the daemon of this computer gives
    /// it.
    pub fn named(&self, name: &str) -> String {
        match self.name() {
            None => name.to_owned(),
            Some(computer) => format!("{computer}{SEPARATOR}{name}"),
        }
    }

    /// The same of a session.
    pub fn session(&self, id: &SessionId) -> SessionId {
        match self.name() {
            None => id.clone(),
            Some(_) => SessionId::new(self.named(id.as_str())),
        }
    }

    /// The same of a number.
    pub fn number(&self, id: u64) -> u64 {
        if id >> MARK_SHIFT != 0 {
            // Not a number a daemon gives today: left as it is.
            return id;
        }
        id | (u64::from(self.mark()) << MARK_SHIFT)
    }

    /// Names by this computer what its daemon says of a session.
    pub fn name_session(&self, info: &mut SessionInfo) {
        if self.is_here() {
            return;
        }
        info.id = self.session(&info.id);
        info.repository = self.named(&info.repository);
        for proposal in &mut info.proposals {
            proposal.id = self.number(proposal.id);
        }
        for handover in &mut info.handovers {
            handover.id = self.number(handover.id);
            handover.from = self.session(&handover.from);
            handover.to = self.session(&handover.to);
        }
    }

    /// The same of a worktree.
    pub fn name_worktree(&self, worktree: &mut WorktreeInfo) {
        if self.is_here() {
            return;
        }
        worktree.repository = self.named(&worktree.repository);
        for proposal in &mut worktree.proposals {
            proposal.id = self.number(proposal.id);
        }
        let session = |session: &mut Option<SessionId>| {
            if let Some(id) = session {
                *id = self.session(id);
            }
        };
        if let Some(readiness) = &mut worktree.readiness {
            session(&mut readiness.session);
            if let Some(review) = &mut readiness.review {
                session(&mut review.session);
            }
        }
        if let Some(update) = &mut worktree.update {
            session(&mut update.session);
        }
        if let Some(together) = &mut worktree.together {
            session(&mut together.tests);
            session(&mut together.agent);
            if let Some(review) = &mut together.review {
                session(&mut review.session);
            }
        }
        for program in worktree
            .remains
            .iter_mut()
            .flat_map(|known| &mut known.programs)
        {
            session(&mut program.session);
        }
    }

    /// The same of a repository.
    pub fn name_repository(&self, repository: &mut RepositoryInfo) {
        repository.name = self.named(&repository.name);
    }

    /// The same of what waits for the user.
    pub fn name_questions(&self, list: &mut QuestionList) {
        if self.is_here() {
            return;
        }
        let session = |session: &mut Option<SessionId>| {
            if let Some(id) = session {
                *id = self.session(id);
            }
        };
        for question in &mut list.questions {
            question.id = self.number(question.id);
            session(&mut question.session);
            session(&mut question.to);
            question.repository = self.named(&question.repository);
            question.replaces = question.replaces.map(|id| self.number(id));
            if let QuestionStep::Replaced(id) = &mut question.step {
                *id = self.number(*id);
            }
        }
        for follow_up in &mut list.follow_ups {
            follow_up.id = self.number(follow_up.id);
            session(&mut follow_up.session);
            follow_up.repository = self.named(&follow_up.repository);
        }
        for sheet in &mut list.sheets {
            sheet.id = self.number(sheet.id);
            session(&mut sheet.session);
            sheet.repository = self.named(&sheet.repository);
        }
        for answer in &mut list.decided {
            answer.id = self.number(answer.id);
            answer.to = self.session(&answer.to);
            answer.repository = self.named(&answer.repository);
        }
    }
}

/// The name of the computer that a name of a client is of, if it is not
/// this one, and the name its daemon gives.
pub fn split(name: &str) -> (Option<&str>, &str) {
    match name.split_once(SEPARATOR) {
        Some((computer, name)) => (Some(computer), name),
        None => (None, name),
    }
}

/// The name of the computer a name of a client is of; `None` for this
/// computer.
pub fn computer_of(name: &str) -> Option<&str> {
    split(name).0
}

/// The name a daemon gives to what a client calls `name`.
pub fn bare(name: &str) -> &str {
    split(name).1
}

/// Whether a number of a client was given by the daemon of this
/// computer.
pub fn is_of_this_computer(id: u64) -> bool {
    mark_in(id) == 0
}

/// The mark of the computer in a number of a client; 0 for this one.
pub fn mark_in(id: u64) -> u16 {
    (id >> MARK_SHIFT) as u16
}

/// The number the daemon gave.
pub fn number_in(id: u64) -> u64 {
    id & ((1 << MARK_SHIFT) - 1)
}

/// The marks of the numbers of paired computers, in the order of their
/// names: from the name, so that a number kept in a file is of the
/// same computer the next time, and the next free one when two names give
/// the same.
pub fn marks<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<(&'a str, u16)> {
    let mut marks: Vec<(&str, u16)> = Vec::new();
    for name in names {
        // FNV-1a, folded to 16 bits.
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let mut mark = ((hash ^ (hash >> 16) ^ (hash >> 32) ^ (hash >> 48)) & 0xffff) as u16;
        while mark == 0 || marks.iter().any(|(_, taken)| *taken == mark) {
            mark = mark.wrapping_add(1);
        }
        marks.push((name, mark));
    }
    marks
}

#[cfg(test)]
mod tests {
    use gypaete_proto::{
        Handover, HandoverStep, ProgramThere, Proposal, Question, Readiness, Remains, Status,
    };
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, repository: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "sh".to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
            agent: String::new(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: repository.to_owned(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    #[test]
    fn what_another_computer_tells_is_named_by_it_and_given_back_bare() {
        let desktop = Computer::paired("desktop", 7);
        let mut info = SessionInfo {
            proposals: vec![Proposal {
                id: 1_766_000_000_000,
                ..Proposal::default()
            }],
            handovers: vec![Handover {
                id: 3,
                from: SessionId::new("4"),
                to: SessionId::new("5"),
                from_worktree: String::new(),
                to_worktree: String::new(),
                summary: String::new(),
                message: String::new(),
                at_once: false,
                step: HandoverStep::default(),
            }],
            ..session("4", "gypaete")
        };
        desktop.name_session(&mut info);
        assert_eq!(info.id.as_str(), "desktop/4");
        assert_eq!(info.repository, "desktop/gypaete");
        assert_eq!(info.handovers[0].to.as_str(), "desktop/5");
        assert_eq!(split(info.id.as_str()), (Some("desktop"), "4"));
        let number = info.proposals[0].id;
        assert_eq!((mark_in(number), number_in(number)), (7, 1_766_000_000_000));

        // What is outside of every repository there is somewhere of its own.
        let mut loose = session("1", "");
        desktop.name_session(&mut loose);
        assert_eq!(split(&loose.repository), (Some("desktop"), ""));

        // This computer names nothing.
        let mut here = session("4", "");
        Computer::here().name_session(&mut here);
        assert_eq!(split(here.id.as_str()), (None, "4"));
        assert_eq!(Computer::here().number(3), 3);

        let mut worktree = WorktreeInfo {
            repository: "gypaete".to_owned(),
            readiness: Some(Readiness {
                session: Some(SessionId::new("4")),
                ..Readiness::default()
            }),
            remains: Some(Remains {
                programs: vec![ProgramThere {
                    name: "cargo".to_owned(),
                    session: Some(SessionId::new("4")),
                }],
                ..Remains::default()
            }),
            ..WorktreeInfo::default()
        };
        desktop.name_worktree(&mut worktree);
        let there = worktree.remains.as_ref().expect("something is left");
        let session = there.programs[0].session.as_ref();
        assert_eq!(session.map(SessionId::as_str), Some("desktop/4"));
        let readiness = worktree.readiness.as_ref().expect("still ready");
        assert_eq!(
            readiness.session.as_ref().map(SessionId::as_str),
            Some("desktop/4")
        );

        let mut list = QuestionList {
            questions: vec![Question {
                id: 2,
                step: QuestionStep::Replaced(1),
                ..Question::default()
            }],
            ..QuestionList::default()
        };
        desktop.name_questions(&mut list);
        assert_eq!(number_in(list.questions[0].id), 2);
        assert_eq!(
            list.questions[0].step,
            QuestionStep::Replaced(desktop.number(1))
        );
    }

    #[test]
    fn each_paired_computer_has_a_mark_of_its_own_that_stays() {
        let marks = marks(["desktop", "laptop", "desktop"]);
        assert_ne!(marks[0].1, marks[1].1);
        assert_ne!(marks[0].1, marks[2].1);
        assert!(marks.iter().all(|(_, mark)| *mark != 0));
        assert_eq!(super::marks(["desktop"])[0], marks[0]);
    }
}
