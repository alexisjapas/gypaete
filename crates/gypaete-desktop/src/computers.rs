//! The other computers in the window (ADR 0050, ADR 0052): one connection
//! per computer, and the names the window gives to what each one tells.
//!
//! Each daemon numbers its sessions, questions and proposals as it does.
//! The window names what another computer tells by that computer as well:
//! a name `n` of the daemon of `desktop` is `desktop/n` in the window, a
//! session as a repository, and a number has the mark of its computer in
//! its highest bits. A daemon never puts a `/` in a name: a repository is
//! named with letters, digits, `.`, `_` and `-`, a session by a plain
//! identifier, a worktree by a directory. So what has no computer in its
//! name is of this computer, there and in `window.json`, where what was
//! kept before still reads the same.
//!
//! A request is made of the daemon of the computer whose names it carries,
//! with the names that daemon gives, and what it answers is named again by
//! its computer. Another computer is sent nothing of this one: no
//! directory, no environment, no `PATH`.

use std::sync::Arc;

use gypaete_client::{
    AgentInfo, AnswerDecision, ChangedLines, Client, ClientError, CommitChanges, Comparison,
    CreateSession, DecisionList, Document, Leaks, LookForLeaks, Overview, QueryAnswer,
    QuestionChange, QuestionList, QuestionStep, ReadChange, ReadDecisionDocument, ReadPicture,
    RemoteEvent, RemoteTerminal, RepositoryInfo, SessionId, SessionInfo, Setup, SetupDone,
    StartSession, VersionMade, VersionPlan, WorktreeChanges, WorktreeInfo,
};

/// What parts the name of a computer from a name its daemon gives.
const SEPARATOR: char = '/';

/// Where the mark of a computer is in a number: the daemons give numbers
/// far below, counted from 1 or from the time in milliseconds.
const MARK_SHIFT: u32 = 48;

/// The computer something is on, in the window: this one, or a paired
/// one, by its name and the mark of its numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Computer(Option<Paired>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Paired {
    name: Arc<str>,
    mark: u16,
}

impl Computer {
    /// This computer.
    pub(crate) fn here() -> Self {
        Self(None)
    }

    /// The paired computer called `name`, whose numbers have `mark`, which
    /// is not 0.
    pub(crate) fn paired(name: &str, mark: u16) -> Self {
        debug_assert_ne!(mark, 0);
        Self(Some(Paired {
            name: name.into(),
            mark,
        }))
    }

    /// Its name; `None` for this computer, which has none to give.
    pub(crate) fn name(&self) -> Option<&str> {
        self.0.as_ref().map(|paired| &*paired.name)
    }

    pub(crate) fn is_here(&self) -> bool {
        self.0.is_none()
    }

    fn mark(&self) -> u16 {
        self.0.as_ref().map_or(0, |paired| paired.mark)
    }

    /// What the window calls `name`, as the daemon of this computer gives
    /// it.
    pub(crate) fn named(&self, name: &str) -> String {
        match self.name() {
            None => name.to_owned(),
            Some(computer) => format!("{computer}{SEPARATOR}{name}"),
        }
    }

    /// The same of a session.
    pub(crate) fn session(&self, id: &SessionId) -> SessionId {
        match self.name() {
            None => id.clone(),
            Some(_) => SessionId::new(self.named(id.as_str())),
        }
    }

    /// The same of a number.
    pub(crate) fn number(&self, id: u64) -> u64 {
        if id >> MARK_SHIFT != 0 {
            // Not a number a daemon gives today: left as it is.
            return id;
        }
        id | (u64::from(self.mark()) << MARK_SHIFT)
    }

    /// Names by this computer what its daemon says of a session.
    pub(crate) fn name_session(&self, info: &mut SessionInfo) {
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
    pub(crate) fn name_worktree(&self, worktree: &mut WorktreeInfo) {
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
        }
    }

    /// The same of a repository.
    pub(crate) fn name_repository(&self, repository: &mut RepositoryInfo) {
        repository.name = self.named(&repository.name);
    }

    /// The same of what waits for the user.
    pub(crate) fn name_questions(&self, list: &mut QuestionList) {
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

/// The name of the computer that a name of the window is of, if it is not
/// this one, and the name its daemon gives.
pub(crate) fn split(name: &str) -> (Option<&str>, &str) {
    match name.split_once(SEPARATOR) {
        Some((computer, name)) => (Some(computer), name),
        None => (None, name),
    }
}

/// The name of the computer a name of the window is of; `None` for this
/// computer.
pub(crate) fn computer_of(name: &str) -> Option<&str> {
    split(name).0
}

/// The name a daemon gives to what the window calls `name`.
pub(crate) fn bare(name: &str) -> &str {
    split(name).1
}

/// Whether a number of the window was given by the daemon of this
/// computer.
pub(crate) fn is_of_this_computer(id: u64) -> bool {
    mark_in(id) == 0
}

/// The mark of the computer in a number of the window; 0 for this one.
fn mark_in(id: u64) -> u16 {
    (id >> MARK_SHIFT) as u16
}

/// The number the daemon gave.
pub(crate) fn number_in(id: u64) -> u64 {
    id & ((1 << MARK_SHIFT) - 1)
}

/// The marks of the numbers of paired computers, in the order of their
/// names: from the name, so that a number kept in `window.json` is of the
/// same computer the next time, and the next free one when two names give
/// the same.
pub(crate) fn marks<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<(&'a str, u16)> {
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

/// Why nothing can be asked of a computer.
fn away(computer: &Computer) -> ClientError {
    match computer.name() {
        None => ClientError::Disconnected,
        Some(name) => ClientError::Away(name.to_owned()),
    }
}

/// The daemons of the computers of the window, as they are connected at
/// one moment: what a request is made with, away from the UI thread.
#[derive(Clone, Default)]
pub(crate) struct Daemons {
    here: Option<Client>,
    others: Vec<(Computer, Option<Client>)>,
}

impl Daemons {
    pub(crate) fn new(here: Option<Client>, others: Vec<(Computer, Option<Client>)>) -> Self {
        Self { here, others }
    }

    /// The computer called `name`, or this one for `None`. A name of no
    /// paired computer is one, without a connection.
    pub(crate) fn computer(&self, name: Option<&str>) -> Computer {
        let Some(name) = name else {
            return Computer::here();
        };
        let known = self.others.iter().map(|(computer, _)| computer);
        known
            .clone()
            .find(|computer| computer.name() == Some(name))
            .cloned()
            .unwrap_or_else(|| {
                let marks = marks(known.filter_map(Computer::name).chain([name]));
                Computer::paired(name, marks.last().map_or(1, |(_, mark)| *mark))
            })
    }

    /// The connection to the daemon of a computer.
    pub(crate) fn client(&self, computer: &Computer) -> Result<&Client, ClientError> {
        let client = match computer.name() {
            None => self.here.as_ref(),
            Some(name) => self
                .others
                .iter()
                .find(|(other, _)| other.name() == Some(name))
                .and_then(|(_, client)| client.as_ref()),
        };
        client.ok_or_else(|| away(computer))
    }

    /// The computer of a name of the window, and the name its daemon gives.
    fn of_name<'a>(&self, name: &'a str) -> Result<(&Client, &'a str), ClientError> {
        let (computer, name) = split(name);
        let client = self.client(&self.computer(computer))?;
        Ok((client, name))
    }

    fn of_session(&self, id: &SessionId) -> Result<(&Client, SessionId), ClientError> {
        let (client, id) = self.of_name(id.as_str())?;
        Ok((client, SessionId::new(id)))
    }

    /// The computer a number of the window is of.
    pub(crate) fn computer_of_number(&self, id: u64) -> Computer {
        let mark = mark_in(id);
        let found = self.others.iter().find(|(other, _)| other.mark() == mark);
        found.map_or_else(Computer::here, |(other, _)| other.clone())
    }

    /// Gives every daemon the colors of the window.
    pub(crate) fn set_palette(&self, palette: &gypaete_term::Palette) {
        let others = self.others.iter().filter_map(|(_, client)| client.as_ref());
        for client in self.here.iter().chain(others) {
            client.set_palette(palette.clone());
        }
    }

    /// The computer whose number this is, and the number its daemon gave.
    fn of_number(&self, id: u64) -> Result<(&Client, Computer, u64), ClientError> {
        let mark = mark_in(id);
        let computer = if mark == 0 {
            Computer::here()
        } else {
            let found = self.others.iter().find(|(other, _)| other.mark() == mark);
            found
                .map(|(other, _)| other.clone())
                .ok_or_else(|| ClientError::Away("the computer that gave this number".to_owned()))?
        };
        Ok((self.client(&computer)?, computer, number_in(id)))
    }

    // ------------------------------------------------------------ Sessions

    /// Creates a session on `computer`. On another computer it is created
    /// with nothing of this one: its directory is one of the computer it
    /// runs on, which the window had from there, or none for the home
    /// directory there.
    pub(crate) fn create_session(
        &self,
        computer: &Computer,
        mut create: CreateSession,
    ) -> Result<SessionInfo, ClientError> {
        if !computer.is_here() {
            create.env.clear();
            if let Some(worktree) = &mut create.worktree {
                worktree.repository = bare(&worktree.repository).to_owned();
            }
        }
        create.proposal = number_in(create.proposal);
        let mut info = self.client(computer)?.create_session(create)?;
        computer.name_session(&mut info);
        Ok(info)
    }

    pub(crate) fn start_session(
        &self,
        session: &SessionId,
        mut start: StartSession,
    ) -> Result<SessionInfo, ClientError> {
        let computer = self.computer(computer_of(session.as_str()));
        if !computer.is_here() {
            start.env.clear();
        }
        let (client, id) = self.of_session(session)?;
        let mut info = client.start_session(&id, start)?;
        computer.name_session(&mut info);
        Ok(info)
    }

    pub(crate) fn close_session(&self, session: &SessionId) -> Result<(), ClientError> {
        let (client, id) = self.of_session(session)?;
        client.close_session(&id)
    }

    pub(crate) fn attach(
        &self,
        session: &SessionId,
        on_event: impl Fn(RemoteEvent) + Send + Sync + 'static,
    ) -> Result<RemoteTerminal, ClientError> {
        let (client, id) = self.of_session(session)?;
        client.attach(&id, on_event)
    }

    pub(crate) fn tell_agent(
        &self,
        session: &SessionId,
        words: &str,
        besides: &str,
    ) -> Result<(), ClientError> {
        let (client, id) = self.of_session(session)?;
        client.tell_agent(&id, words, besides)
    }

    // ------------------------------------------------- Repositories and worktrees

    /// What the daemon of `computer` lists of its repositories and their
    /// worktrees, named by that computer.
    pub(crate) fn list(
        &self,
        computer: &Computer,
    ) -> Result<(Vec<WorktreeInfo>, Vec<RepositoryInfo>), ClientError> {
        let client = self.client(computer)?;
        let mut worktrees = client.list_worktrees("")?;
        // A daemon older than this window tells no first commit: the
        // repositories of another computer are then shown apart.
        let mut repositories = client.list_repositories().unwrap_or_default();
        worktrees
            .iter_mut()
            .for_each(|worktree| computer.name_worktree(worktree));
        repositories
            .iter_mut()
            .for_each(|repository| computer.name_repository(repository));
        Ok((worktrees, repositories))
    }

    pub(crate) fn remove_repository(&self, name: &str) -> Result<(), ClientError> {
        let (client, name) = self.of_name(name)?;
        client.remove_repository(name)
    }

    pub(crate) fn move_repository(&self, name: &str, before: &str) -> Result<(), ClientError> {
        let (client, name) = self.of_name(name)?;
        client.move_repository(name, bare(before))
    }

    pub(crate) fn move_worktree(
        &self,
        repository: &str,
        name: &str,
        before: &str,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.move_worktree(repository, name, before)
    }

    pub(crate) fn remove_worktree(
        &self,
        repository: &str,
        name: &str,
        force: bool,
        close: &[SessionId],
        delete_branch: bool,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        let close: Vec<SessionId> = close
            .iter()
            .map(|id| SessionId::new(bare(id.as_str())))
            .collect();
        client.remove_worktree(repository, name, force, &close, delete_branch)
    }

    pub(crate) fn propose_worktree(&self, repository: &str) -> Result<String, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.propose_worktree(repository)
    }

    pub(crate) fn compare_worktree(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Comparison, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.compare_worktree(repository, name)
    }

    pub(crate) fn read_overview(&self, repository: &str) -> Result<Overview, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_overview(repository)
    }

    pub(crate) fn read_decisions(
        &self,
        repository: &str,
        other_mains: &[String],
    ) -> Result<DecisionList, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_decisions(repository, other_mains)
    }

    /// Gives an answer to the daemon of the session it is for, and returns
    /// its number.
    pub(crate) fn decide(&self, answer: AnswerDecision) -> Result<u64, ClientError> {
        let computer = self.computer(computer_of(answer.to.as_str()));
        let (client, to) = self.of_session(&answer.to)?;
        let id = client.decide(AnswerDecision { to, ..answer })?;
        Ok(computer.number(id))
    }

    pub(crate) fn take_back_decision(&self, id: u64) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.take_back_decision(id)
    }

    pub(crate) fn read_setup(&self, repository: &str) -> Result<Setup, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_setup(repository)
    }

    pub(crate) fn skip_setup(
        &self,
        repository: &str,
        key: &str,
        skipped: bool,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.skip_setup(repository, key, skipped)
    }

    pub(crate) fn settle_setup(
        &self,
        repository: &str,
        key: &str,
        seen: &str,
    ) -> Result<SetupDone, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.settle_setup(repository, key, seen)
    }

    pub(crate) fn plan_version(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<VersionPlan, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.plan_version(repository, name)
    }

    pub(crate) fn make_version(
        &self,
        repository: &str,
        made: VersionMade,
    ) -> Result<SetupDone, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.make_version(repository, made)
    }

    pub(crate) fn read_decision_document(
        &self,
        read: ReadDecisionDocument,
    ) -> Result<Document, ClientError> {
        let (client, repository) = self.of_name(&read.repository)?;
        client.read_decision_document(ReadDecisionDocument {
            repository: repository.to_owned(),
            ..read
        })
    }

    pub(crate) fn list_changes(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<WorktreeChanges, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.list_changes(repository, name)
    }

    pub(crate) fn read_change(&self, mut read: ReadChange) -> Result<ChangedLines, ClientError> {
        let name = read.repository.clone();
        let (client, repository) = self.of_name(&name)?;
        read.repository = repository.to_owned();
        client.read_change(read)
    }

    pub(crate) fn read_picture(&self, mut read: ReadPicture) -> Result<Vec<u8>, ClientError> {
        let name = read.repository.clone();
        let (client, repository) = self.of_name(&name)?;
        read.repository = repository.to_owned();
        client.read_picture(read)
    }

    pub(crate) fn commit_changes(&self, mut commit: CommitChanges) -> Result<(), ClientError> {
        let name = commit.repository.clone();
        let (client, repository) = self.of_name(&name)?;
        commit.repository = repository.to_owned();
        client.commit_changes(commit)
    }

    pub(crate) fn push_branch(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.push_branch(repository, name)
    }

    /// The same up to a commit: returns how many come after it.
    pub(crate) fn push_commit(
        &self,
        repository: &str,
        name: &str,
        commit: &str,
    ) -> Result<u64, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.push_commit(repository, name, commit)
    }

    pub(crate) fn pull_branch(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.pull_branch(repository, name)
    }

    pub(crate) fn set_review(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.set_review(repository, on)
    }

    /// The computer is this one without a name.
    pub(crate) fn set_leaks(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.set_leaks(repository, on)
    }

    pub(crate) fn look_for_leaks(&self, mut look: LookForLeaks) -> Result<Leaks, ClientError> {
        let name = look.repository.clone();
        let (client, repository) = self.of_name(&name)?;
        look.repository = repository.to_owned();
        client.look_for_leaks(look)
    }

    pub(crate) fn fetch_remotes(&self, repository: &str) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.fetch_remotes(repository, None)
    }

    pub(crate) fn merge_worktree(
        &self,
        repository: &str,
        name: &str,
        head: &str,
        close: &[SessionId],
        delete_branch: bool,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        let close: Vec<SessionId> = close
            .iter()
            .map(|id| SessionId::new(bare(id.as_str())))
            .collect();
        client.merge_worktree(repository, name, head, &close, delete_branch)
    }

    pub(crate) fn update_worktree(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.update_worktree(repository, name)
    }

    pub(crate) fn leave_worktree(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.leave_worktree(repository, name)
    }

    pub(crate) fn rename_branch(
        &self,
        repository: &str,
        worktree: &str,
        branch: &str,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.rename_branch(repository, worktree, branch)
    }

    /// Says that a worktree is ready, or no longer is. `directory` is a
    /// directory of the computer of `repository`.
    pub(crate) fn mark_ready(
        &self,
        repository: &str,
        directory: &str,
        summary: &str,
        session: Option<SessionId>,
    ) -> Result<Comparison, ClientError> {
        let (client, _) = self.of_name(repository)?;
        let session = session.map(|id| SessionId::new(bare(id.as_str())));
        client.mark_ready(directory, summary, session)
    }

    pub(crate) fn unmark_ready(
        &self,
        repository: &str,
        directory: &str,
    ) -> Result<(), ClientError> {
        let (client, _) = self.of_name(repository)?;
        client.unmark_ready(directory)
    }

    /// The agents the daemon of a computer lists. `path` is where this
    /// computer looks for their programs, which means nothing on another.
    pub(crate) fn list_agents(
        &self,
        computer: &Computer,
        path: &str,
    ) -> Result<Vec<AgentInfo>, ClientError> {
        let path = if computer.is_here() { path } else { "" };
        self.client(computer)?.list_agents(path)
    }

    // ---------------------------------------------- Proposals and handovers

    pub(crate) fn dismiss_proposal(&self, id: u64, reason: &str) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.dismiss_proposal(id, reason)
    }

    pub(crate) fn end_handover(&self, id: u64, withdraw: bool) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.end_handover(id, withdraw)
    }

    // ------------------------------------------------------------ Questions

    pub(crate) fn list_questions(&self, computer: &Computer) -> Result<QuestionList, ClientError> {
        let mut list = self.client(computer)?.list_questions()?;
        computer.name_questions(&mut list);
        Ok(list)
    }

    pub(crate) fn answer(
        &self,
        id: u64,
        answers: Vec<QueryAnswer>,
        to: Option<SessionId>,
    ) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        let to = to.map(|to| SessionId::new(bare(to.as_str())));
        client.answer(id, answers, to)
    }

    pub(crate) fn change_question(
        &self,
        id: u64,
        change: QuestionChange,
    ) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.change_question(id, change)
    }

    pub(crate) fn read_document(&self, id: u64) -> Result<Document, ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.read_document(id)
    }

    /// Writes down something to follow, on the computer of `repository`.
    pub(crate) fn follow(
        &self,
        session: Option<SessionId>,
        repository: &str,
        text: &str,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        let session = session.map(|id| SessionId::new(bare(id.as_str())));
        client.follow(session, repository, text)
    }

    pub(crate) fn tick_follow_up(&self, id: u64, done: bool) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.tick_follow_up(id, done)
    }

    /// Says that sheets were seen, to the daemon of each.
    pub(crate) fn seen_sheets(&self, ids: Vec<u64>) -> Result<(), ClientError> {
        let mut by_computer: Vec<(&Client, Vec<u64>)> = Vec::new();
        for id in ids {
            let (client, _, id) = self.of_number(id)?;
            match by_computer
                .iter_mut()
                .find(|(known, _)| std::ptr::eq(*known, client))
            {
                Some((_, ids)) => ids.push(id),
                None => by_computer.push((client, vec![id])),
            }
        }
        for (client, ids) in by_computer {
            client.seen_sheets(ids)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Handover, HandoverStep, Proposal, Question, Readiness, Status};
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
            ..WorktreeInfo::default()
        };
        desktop.name_worktree(&mut worktree);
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

    #[test]
    fn a_request_goes_to_the_computer_its_names_are_of() {
        let daemons = Daemons::new(None, vec![(Computer::paired("desktop", 7), None)]);
        let away = daemons
            .close_session(&SessionId::new("desktop/4"))
            .expect_err("no connection");
        assert!(matches!(away, ClientError::Away(name) if name == "desktop"));
        let here = daemons
            .close_session(&SessionId::new("4"))
            .expect_err("no connection");
        assert!(matches!(here, ClientError::Disconnected));
        assert_eq!(daemons.computer(Some("desktop")).mark(), 7);
        assert_eq!(daemons.computer(None), Computer::here());
    }
}
