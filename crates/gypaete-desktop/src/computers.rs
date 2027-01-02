//! The daemons of the computers of the window (ADR 0050, ADR 0052): one
//! connection per computer, and requests in the names of the window, which
//! are those of [`gypaete_client::names`].
//!
//! A request is made of the daemon of the computer whose names it carries,
//! with the names that daemon gives, and what it answers is named again by
//! its computer. Another computer is sent nothing of this one: no
//! directory, no environment, no `PATH`.

pub(crate) use gypaete_client::names::{Computer, bare, computer_of, number_in};
use gypaete_client::names::{mark_in, marks, split};
use gypaete_client::{
    AgentInfo, AnswerDecision, AutoRequest, Candidate, ChangedLines, CheckLog, Client, ClientError,
    Combination, CommitChanges, Comparison, CreateSession, DecisionList, Discussion, Document,
    ErrorCode, JoinedMain, Leaks, LookForLeaks, OpenPullRequest, Overview, PullRequest,
    PullRequestDraft, QueryAnswer, QuestionChange, QuestionList, ReadChange, ReadDecisionDocument,
    ReadPicture, RemoteEvent, RemoteTerminal, RepositoryInfo, SessionId, SessionInfo, Setup,
    SetupDone, StartSession, SwitchSession, TogetherRequest, VersionMade, VersionPlan,
    WorktreeChanges, WorktreeInfo,
};

/// Why nothing can be asked of a computer.
fn away(computer: &Computer) -> ClientError {
    match computer.name() {
        None => ClientError::Disconnected,
        Some(name) => ClientError::Away(name.to_owned()),
    }
}

/// What is asked about merges, as the daemon of `computer` takes it: with the
/// names it gives, and nothing of this computer if it is another one.
fn for_its_daemon(mut asked: TogetherRequest, computer: &Computer) -> TogetherRequest {
    let start = match &mut asked {
        TogetherRequest::Merge(merge) => {
            for id in &mut merge.close {
                *id = SessionId::new(bare(id.as_str()));
            }
            for id in &mut merge.unanswered {
                *id = number_in(*id);
            }
            Some(&mut merge.start)
        }
        TogetherRequest::Repair(start)
        | TogetherRequest::WriteCheck(start)
        | TogetherRequest::OnceReviewed { start, .. } => Some(start),
        TogetherRequest::Try(_)
        | TogetherRequest::Cancel
        | TogetherRequest::Agree { .. }
        | TogetherRequest::NotOnceReviewed(_)
        | TogetherRequest::Unknown => None,
    };
    if let Some(start) = start.filter(|_| !computer.is_here()) {
        start.env.clear();
    }
    asked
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

    /// As [`Self::create_session`], where nobody is there to be asked whether
    /// the files can be trusted: unless somebody said so before, the agent
    /// starts in its terminal, which asks it.
    pub(crate) fn create_unattended(
        &self,
        computer: &Computer,
        mut create: CreateSession,
    ) -> Result<SessionInfo, ClientError> {
        match self.create_session(computer, create.clone()) {
            Err(ClientError::Refused(refusal)) if refusal.code == ErrorCode::NotTrusted => {
                create.conversation = false;
                self.create_session(computer, create)
            }
            started => started,
        }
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

    /// Has the agent of a session go on in its terminal, or without it.
    pub(crate) fn switch_session(
        &self,
        session: &SessionId,
        mut switch: SwitchSession,
    ) -> Result<SessionInfo, ClientError> {
        let computer = self.computer(computer_of(session.as_str()));
        if !computer.is_here() {
            switch.start.env.clear();
        }
        let (client, id) = self.of_session(session)?;
        let mut info = client.switch_session(&id, switch)?;
        computer.name_session(&mut info);
        Ok(info)
    }

    /// Asks the computer of a repository for something about its auto-mode
    /// (ADR 0070).
    pub(crate) fn auto(&self, repository: &str, mut asked: AutoRequest) -> Result<(), ClientError> {
        if !self.computer(computer_of(repository)).is_here() {
            match &mut asked {
                AutoRequest::Begin(begin) => begin.start.env.clear(),
                AutoRequest::Foresee(foresee) => foresee.start.env.clear(),
                _ => {}
            }
        }
        let (client, repository) = self.of_name(repository)?;
        client.auto(repository, asked)
    }

    /// Joins the main branch a paired computer has of a repository into the
    /// one of the computer of that repository (ADR 0053): `with` is the name
    /// that computer gives it.
    pub(crate) fn join_main(
        &self,
        repository: &str,
        with: &str,
        mut start: StartSession,
    ) -> Result<JoinedMain, ClientError> {
        let computer = self.computer(computer_of(repository));
        if !computer.is_here() {
            start.env.clear();
        }
        let (client, repository) = self.of_name(repository)?;
        let mut joined = client.join_main(repository, with, start)?;
        if let JoinedMain::ToAgent(session) = &mut joined {
            computer.name_session(session);
        }
        Ok(joined)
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

    pub(crate) fn remove_finished(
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
        client.remove_finished(repository, name, head, &close, delete_branch)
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

    pub(crate) fn set_pull_requests(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.set_pull_requests(repository, on)
    }

    pub(crate) fn read_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Option<PullRequest>, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_pull_request(repository, name)
    }

    pub(crate) fn prepare_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<PullRequestDraft, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.prepare_pull_request(repository, name)
    }

    pub(crate) fn open_pull_request(
        &self,
        repository: &str,
        name: &str,
        open: OpenPullRequest,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.open_pull_request(repository, name, open)
    }

    pub(crate) fn read_check_log(
        &self,
        repository: &str,
        name: &str,
        job: &str,
    ) -> Result<CheckLog, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_check_log(repository, name, job)
    }

    pub(crate) fn read_discussions(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Vec<Discussion>, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.read_discussions(repository, name)
    }

    pub(crate) fn tell_check(
        &self,
        repository: &str,
        name: &str,
        job: &str,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.tell_check(repository, name, job)
    }

    pub(crate) fn tell_discussions(
        &self,
        repository: &str,
        name: &str,
        ids: Vec<String>,
    ) -> Result<(), ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.tell_discussions(repository, name, ids)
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

    /// Which of these worktrees of a repository can be merged at once.
    pub(crate) fn try_together(
        &self,
        repository: &str,
        candidates: &[Candidate],
    ) -> Result<Combination, ClientError> {
        let (client, repository) = self.of_name(repository)?;
        client.try_together(repository, candidates)
    }

    /// Asks for something about the merges of a repository, on its computer.
    /// Returns the session that was started for it, if one was.
    pub(crate) fn together(
        &self,
        repository: &str,
        asked: TogetherRequest,
    ) -> Result<Option<SessionInfo>, ClientError> {
        let computer = self.computer(computer_of(repository));
        let (client, repository) = self.of_name(repository)?;
        let mut started = client.together(repository, for_its_daemon(asked, &computer))?;
        if let Some(session) = &mut started {
            computer.name_session(session);
        }
        Ok(started)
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

    /// Says that a proposal is about to be started on another computer than
    /// that of its agent, or that it was not after all.
    pub(crate) fn hold_proposal(&self, id: u64, held: bool) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.hold_proposal(id, held)
    }

    /// Forgets a proposal that was started on another computer than that of
    /// its agent.
    pub(crate) fn started_elsewhere(&self, id: u64) -> Result<(), ClientError> {
        let (client, _, id) = self.of_number(id)?;
        client.started_elsewhere(id)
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
    use gypaete_client::{MergeTogether, StartSession};

    use super::*;

    #[test]
    fn a_merge_on_another_computer_is_asked_with_its_names_and_nothing_of_this_one() {
        let desktop = Computer::paired("desktop", 7);
        let start = || StartSession {
            env: vec![("TOKEN".to_owned(), "secret".to_owned())],
            ..StartSession::default()
        };
        let asked = |computer: &Computer| {
            let merge = MergeTogether {
                close: vec![computer.session(&SessionId::new("4"))],
                unanswered: vec![computer.number(3)],
                start: start(),
                ..MergeTogether::default()
            };
            match for_its_daemon(TogetherRequest::Merge(merge), computer) {
                TogetherRequest::Merge(merge) => merge,
                other => panic!("it became {other:?}"),
            }
        };
        for (computer, env) in [(&desktop, Vec::new()), (&Computer::here(), start().env)] {
            let merge = asked(computer);
            assert_eq!(merge.close, [SessionId::new("4")]);
            assert_eq!(merge.unanswered, [3]);
            assert_eq!(merge.start.env, env);
        }
        let worktree = Candidate::default();
        for asked in [
            TogetherRequest::Repair(start()),
            TogetherRequest::WriteCheck(start()),
            TogetherRequest::OnceReviewed {
                worktree,
                start: start(),
            },
        ] {
            let sent = format!("{:?}", for_its_daemon(asked, &desktop));
            assert!(!sent.contains("secret"), "{sent}");
        }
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
