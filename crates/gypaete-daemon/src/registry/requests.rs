//! The requests of the clients, and the threads that work for them.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, SyncSender};
use std::thread;

use gypaete_proto::{
    ClientRequest, ErrorCode, ErrorReply, HostRequest, Input, ServerEvent, ServerReply, SessionId,
    SetupAbout,
};

use crate::repositories::{Closing, Removal, Repositories, Running};

use super::{Event, Listing, Registry, Request};

/// Removes a worktree, merged first if it is to be. It is not removed under
/// a session, unless the user agreed to close it. What runs is asked for by
/// the thread that removes, at the moment it is about to: what ran when the
/// request came may be out of date by then.
fn remove_worktree(
    all: &Repositories,
    removal: Removal<'_>,
    events: &SyncSender<Event>,
) -> Result<ServerReply, ErrorReply> {
    all.remove_worktree(
        removal,
        || what_runs(events),
        |sessions| close_and_wait(events, sessions),
    )
    .map(|()| ServerReply::Ok)
}

/// Asks what runs, from another thread than the one that owns the state.
/// `None` when that one is no more.
pub(super) fn what_runs(events: &SyncSender<Event>) -> Option<Running> {
    let (reply, answer) = mpsc::sync_channel(1);
    events.send(Event::Running { reply }).ok()?;
    answer.recv().ok()
}

/// Has sessions closed, from another thread too, and waits until they are.
pub(super) fn close_and_wait(events: &SyncSender<Event>, sessions: Vec<SessionId>) -> Option<()> {
    let (closed, answer) = mpsc::sync_channel(1);
    events
        .send(Event::CloseSessions { sessions, closed })
        .ok()?;
    answer.recv().ok()
}

/// What a request about repositories does to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Work {
    /// Nothing: it only reads.
    Reads,
    /// It changes the repositories or their worktrees, when it succeeds:
    /// the clients that subscribed are told.
    Changes,
    /// It changes which agents are offered, when it succeeds: the clients
    /// that subscribed are told.
    ChangesAgents,
    /// Changes them in several steps, of which the first can be done when
    /// another fails: they are looked at again either way.
    Merges,
}

impl Registry {
    pub(super) fn handle(&mut self, request: Request, body: ClientRequest) {
        match body {
            ClientRequest::ListSessions => {
                let mut sessions = self.listed();
                sessions.sort_by_key(|info| info.created_unix_ms);
                self.reply(request, ServerReply::Sessions(sessions));
            }
            ClientRequest::Subscribe => {
                if let Some(client) = self.clients.get_mut(&request.client) {
                    client.subscribed = true;
                }
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::CreateSession(_)
            | ClientRequest::StartSession { .. }
            | ClientRequest::SwitchSession { .. }
                if self.quitting.is_some() =>
            {
                self.fail(
                    request,
                    ErrorCode::Failed,
                    "the daemon was asked to stop every session and to stop",
                );
            }
            ClientRequest::CreateSession(create) if create.proposal != 0 => {
                self.create_proposed(request, create);
            }
            ClientRequest::CreateSession(create) if create.choice.is_some() => {
                self.create_chosen(request, create);
            }
            ClientRequest::CreateSession(create) => {
                let fresh = create.fresh;
                self.create(request, create, fresh);
            }
            ClientRequest::StartSession { session, start } => {
                self.start_again(request, &session, start);
            }
            ClientRequest::SwitchSession { session, switch } => {
                self.switch(request, &session, switch);
            }
            ClientRequest::Conversation {
                session,
                request: asked,
            } => self.converse(request, &session, asked),
            ClientRequest::Attach(id) => self.attach(request, &id),
            ClientRequest::Detach(id) => {
                self.detach(request.client, &id);
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::NextFrame(id) => self.next_frame(request, &id),
            ClientRequest::Input { session, input } => {
                // A client that is not attached has no view to bring back.
                // The host must hear of nobody rather than of everybody,
                // which is what no subscription would mean to it.
                let subscription = self.subscription(request.client, &session);
                if !input.report
                    && let Some(known) = self.sessions.get(&session)
                {
                    let status = known.info.status;
                    self.messages.typed(&session, &input.bytes, status);
                }
                let input = Input {
                    report: input.report || subscription.is_none(),
                    ..input
                };
                let subscription = subscription.unwrap_or(0);
                self.send_to_host(
                    &session,
                    HostRequest::Input {
                        subscription,
                        input,
                    },
                );
            }
            ClientRequest::Resize { session, resize } => {
                self.send_to_host(&session, HostRequest::Resize(resize));
            }
            ClientRequest::Scroll { session, lines } => {
                // The view that scrolls is that of the client: one that is
                // not attached has none.
                if let Some(subscription) = self.subscription(request.client, &session) {
                    self.send_to_host(
                        &session,
                        HostRequest::Scroll {
                            subscription,
                            lines,
                        },
                    );
                }
            }
            ClientRequest::SetPalette { session, palette } => {
                // As for scrolling: the colors are those of what the client
                // sees, and one that is not attached sees nothing.
                if let Some(subscription) = self.subscription(request.client, &session) {
                    self.send_to_host(
                        &session,
                        HostRequest::SetPalette {
                            subscription,
                            palette,
                        },
                    );
                }
            }
            ClientRequest::ReadLines { session, read } => {
                self.read_lines(request, &session, read);
            }
            ClientRequest::CloseSession(id) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    // Answered when the host is gone, so that whoever asked
                    // knows the session no longer exists.
                    session.waiting.push(request);
                    self.close(&id);
                } else if self.resuming.iter().any(|(resumed, _)| *resumed == id) {
                    self.fail(
                        request,
                        ErrorCode::Failed,
                        format!("session {id} is being started: ask again in a moment"),
                    );
                } else if self.records.get(&id).is_some() {
                    self.reply(request, ServerReply::Ok);
                    self.close(&id);
                } else {
                    self.no_such_session(request, &id);
                }
            }
            ClientRequest::AgentEvent {
                session,
                event,
                takes_note,
            } => {
                if self.sessions.contains_key(&session) {
                    self.agent_said(request, &session, event, takes_note);
                } else if self.starting.iter().any(|(_, id, _)| *id == session) {
                    // Its program runs already, and this thread has not
                    // heard of its host yet: the report waits for it,
                    // rather than being refused as one of no session.
                    self.early.push((session, request, event));
                } else {
                    self.not_running(request, &session);
                }
            }
            ClientRequest::TellAgent {
                session,
                words,
                besides,
            } => self.tell_agent(request, &session, &words, &besides),
            ClientRequest::ReportUsage { session, usage } => {
                self.usage_said(request, &session, usage);
            }
            ClientRequest::ListUsage => {
                let usage = self.usages.list();
                self.reply(request, ServerReply::Usage(usage));
            }
            ClientRequest::AddRepository { path, name } => {
                self.work(request, Work::Changes, move |all| {
                    all.add(&path, &name).map(ServerReply::Repository)
                });
            }
            ClientRequest::RemoveRepository { name } => {
                self.work(request, Work::Changes, move |all| {
                    all.remove(&name).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::RelocateRepository { name, path } => {
                let events = self.events.clone();
                self.work(request, Work::Changes, move |all| {
                    let relocated = all.relocate(&name, &path)?;
                    let repository = relocated.repository.clone();
                    // Before the answer: whoever has it can start again
                    // what was stopped there.
                    let _ = events.send(Event::Relocated(relocated));
                    Ok(ServerReply::Repository(repository))
                });
            }
            ClientRequest::MoveRepository { name, before } => {
                self.work(request, Work::Changes, move |all| {
                    all.reorder(&name, &before).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::MoveWorktree {
                repository,
                name,
                before,
            } => {
                self.work(request, Work::Changes, move |all| {
                    all.reorder_worktree(&repository, &name, &before)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ListRepositories => {
                self.work(request, Work::Reads, |all| {
                    all.list().map(ServerReply::Repositories)
                });
            }
            ClientRequest::ListWorktrees { repository } => {
                self.work(request, Work::Reads, move |all| {
                    all.worktrees(&repository).map(ServerReply::Worktrees)
                });
            }
            ClientRequest::RemoveWorktree {
                repository,
                name,
                force,
                close,
                delete_branch,
                finished_at,
            } => {
                let events = self.events.clone();
                // With its branch it is done in two steps.
                let work = if delete_branch {
                    Work::Merges
                } else {
                    Work::Changes
                };
                self.work(request, work, move |all| {
                    let removal = Removal {
                        repository: &repository,
                        name: &name,
                        merge: None,
                        asked: false,
                        was_merged: false,
                        finished_at: Some(&*finished_at).filter(|head| !head.is_empty()),
                        force,
                        close: Closing::These(&close),
                        delete_branch,
                    };
                    remove_worktree(all, removal, &events)
                });
            }
            ClientRequest::MergeWorktree {
                repository,
                name,
                head,
                close,
                delete_branch,
            } => {
                // Something else is merged: what went on by itself is over.
                let in_the_set = (self.merges.carried().into_iter())
                    .any(|(of, names)| of == repository && names.contains(&name));
                if !in_the_set {
                    self.end_the_set(&repository);
                }
                if self.merges.has(&repository) {
                    let why = format!(
                        "worktrees of {repository} are being merged together: ask again once \
                         they are"
                    );
                    self.fail(request, ErrorCode::Failed, why);
                    return;
                }
                let events = self.events.clone();
                let next_ticket = Arc::clone(&self.next_ticket);
                let asked = !self.questions.unanswered(&repository, &name).is_empty();
                self.work(request, Work::Merges, move |all| {
                    let removal = Removal {
                        repository: &repository,
                        name: &name,
                        merge: Some(&head),
                        asked,
                        was_merged: false,
                        finished_at: None,
                        force: false,
                        close: Closing::These(&close),
                        delete_branch,
                    };
                    let done = remove_worktree(all, removal, &events);
                    // Also when a step failed: it can be merged all the same.
                    let not_there = |error: &ErrorReply| error.code == ErrorCode::NotFound;
                    if !done.as_ref().is_err_and(not_there) {
                        let ticket = next_ticket.fetch_add(1, Ordering::Relaxed);
                        let _ = events.send(Event::Listed {
                            ticket,
                            worktrees: all.worktrees(&repository),
                            repository,
                            about: Listing::Merged(name),
                        });
                    }
                    done
                });
            }
            ClientRequest::UpdateWorktree { repository, name } => {
                self.list_to_update(repository, Listing::Asked { request, name });
            }
            ClientRequest::LeaveWorktree { repository, name } => {
                self.updates.leave(&repository, &name);
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::ProposeWorktree { repository } => {
                self.work(request, Work::Reads, move |all| {
                    all.propose(&repository).map(ServerReply::ProposedName)
                });
            }
            ClientRequest::CompareWorktree { repository, name } => {
                self.work(request, Work::Reads, move |all| {
                    all.compare(&repository, &name).map(ServerReply::Comparison)
                });
            }
            ClientRequest::ListChanges { repository, name } => {
                let since = self.merges.read_from(&repository, &name);
                self.work(request, Work::Reads, move |all| {
                    all.list_changes(&repository, &name, since)
                        .map(ServerReply::Changes)
                });
            }
            ClientRequest::CommitChanges(commit) => {
                // What the agents do is known here, and checked again there
                // against the name of the repository.
                let sessions = self.listed();
                self.work(request, Work::Changes, move |all| {
                    all.commit_changes(&commit, &sessions)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::PushBranch {
                repository,
                name,
                commit,
            } => {
                self.work(request, Work::Changes, move |all| {
                    let left = if commit.is_empty() {
                        all.push(&repository, &name)?;
                        None
                    } else {
                        Some(all.push_up_to(&repository, &name, &commit)?)
                    };
                    all.refresh_pull_request(&repository, &name);
                    Ok(left.map_or(ServerReply::Ok, |left| ServerReply::Pushed { left }))
                });
            }
            ClientRequest::PullBranch { repository, name } => {
                self.work(request, Work::Changes, move |all| {
                    all.pull(&repository, &name).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::FetchRemotes {
                repository,
                unless_within_seconds,
            } => {
                self.fetch(request, repository, unless_within_seconds);
            }
            ClientRequest::ListMains { follow } => self.list_mains(request, follow),
            ClientRequest::JoinMain {
                repository,
                computer,
                start,
            } => self.join_main(request, repository, computer, start),
            ClientRequest::ReadChange(read) => {
                self.work(request, Work::Reads, move |all| {
                    all.read_change(&read).map(ServerReply::ChangedLines)
                });
            }
            ClientRequest::ReadPicture(read) => {
                self.work(request, Work::Reads, move |all| {
                    all.read_picture(&read).map(ServerReply::Picture)
                });
            }
            ClientRequest::Auto {
                repository,
                request: asked,
            } => self.auto(request, repository, asked),
            ClientRequest::Foreseen { session, topics } => {
                self.foreseen(request, &session, topics);
            }
            ClientRequest::LookForLeaks(look) => {
                self.work(request, Work::Reads, move |all| {
                    all.look_for_leaks(&look).map(ServerReply::Leaks)
                });
            }
            ClientRequest::SetLeaks { repository, on } => {
                self.work(request, Work::Changes, move |all| {
                    all.set_leaks(&repository, on).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ReadLeakSettings => {
                self.work(request, Work::Reads, |all| {
                    Ok(ServerReply::LeakSettings(all.leak_settings()))
                });
            }
            ClientRequest::NextActivity { seen } => {
                let to_tell = self.activities.asked(request, seen);
                self.tell_activity(to_tell);
            }
            ClientRequest::ReadOverview { repository } => {
                self.work(request, Work::Reads, move |all| {
                    let overview = all.overview(&repository)?;
                    Ok(ServerReply::Overview(Box::new(overview)))
                });
            }
            ClientRequest::ReadDecisions {
                repository,
                other_mains,
            } => {
                self.work(request, Work::Reads, move |all| {
                    all.decisions(&repository, &other_mains)
                        .map(ServerReply::Decisions)
                });
            }
            ClientRequest::Setup(setup) => {
                let work = match setup.about {
                    SetupAbout::Read | SetupAbout::Skip { .. } | SetupAbout::PlanVersion { .. } => {
                        Work::Reads
                    }
                    SetupAbout::Settle { .. } | SetupAbout::MakeVersion(_) => Work::Changes,
                };
                self.work(request, work, move |all| all.about_setup(setup));
            }
            ClientRequest::ReadDecisionDocument(read) => {
                self.work(request, Work::Reads, move |all| {
                    all.decision_document(&read).map(ServerReply::Document)
                });
            }
            ClientRequest::MarkReady {
                directory,
                summary,
                session,
                answers,
                card,
            } => {
                if self.said_repaired(request, &directory, &answers) {
                    return;
                }
                self.mark_ready(request, directory, summary, session, answers, card);
            }
            ClientRequest::Reviewed { session, verdict } => {
                self.reviewed(request, &session, verdict);
            }
            ClientRequest::SetReview { repository, on } => {
                self.set_review(request, repository, on);
            }
            ClientRequest::SetPullRequests { repository, on } => {
                self.work(request, Work::Changes, move |all| {
                    all.set_pull_requests(&repository, on)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::Together {
                repository,
                request: asked,
            } => self.together(request, repository, asked),
            ClientRequest::PullRequest {
                repository,
                name,
                request: asked,
            } => self.about_pull_request(request, repository, name, asked),
            ClientRequest::HandOver {
                from,
                to,
                summary,
                message,
                at_once,
            } => {
                let handed = self.hand_over(&from, &to, &summary, &message, at_once);
                let reply = handed.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
                self.reply(request, reply);
            }
            ClientRequest::HoldProposal { id, held } => {
                let reply = self.hold_proposal(request.client, id, held);
                self.reply(
                    request,
                    reply.map_or_else(ServerReply::Error, |()| ServerReply::Ok),
                );
            }
            ClientRequest::EndHandover { id, withdraw } => {
                match self.handovers.end(id, withdraw, &mut self.messages) {
                    Ok(changed) => {
                        self.reply(request, ServerReply::Ok);
                        self.tell_handovers(changed);
                    }
                    Err(error) => self.reply(request, ServerReply::Error(error)),
                }
            }
            ClientRequest::Questions(about) => {
                if let Err(error) = self.about_questions(request, about) {
                    self.reply(request, ServerReply::Error(error));
                }
            }
            ClientRequest::Propose { session, proposal } => {
                self.look_up_proposal(request, session, proposal);
            }
            ClientRequest::DismissProposal {
                id,
                reason,
                started,
            } => {
                let reply = if started {
                    self.forget_proposal(id);
                    Ok(())
                } else {
                    self.dismiss_proposal(id, &reason)
                };
                self.reply(
                    request,
                    reply.map_or_else(ServerReply::Error, |()| ServerReply::Ok),
                );
            }
            ClientRequest::UnmarkReady { directory } => {
                self.work(request, Work::Changes, move |all| {
                    all.unmark_ready(&directory).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::RenameBranch {
                repository,
                worktree,
                branch,
            } => {
                self.work(request, Work::Changes, move |all| {
                    all.rename_branch(&repository, &worktree, &branch)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ListAgents { path } => {
                let agents = Arc::clone(&self.agents);
                self.away(request, Work::Reads, move || {
                    agents.list(&path).map(ServerReply::Agents)
                });
            }
            ClientRequest::SetAgents { offered, preferred } => {
                let agents = Arc::clone(&self.agents);
                self.away(request, Work::ChangesAgents, move || {
                    agents.set(&offered, &preferred).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::StopDaemon => {
                log::info!("asked to stop");
                self.reply(request, ServerReply::Ok);
                // Asked twice, it is told once: fails only when it already
                // was.
                let _ = self.stop_asked.try_send(());
            }
            ClientRequest::Quit => {
                log::info!("asked to stop every session and to stop");
                // First, for the clients that would start a daemon when
                // this one hangs up: they are told before any of it shows.
                if self.quitting.is_none() {
                    self.announce(&ServerEvent::Quitting, Vec::new());
                    let sessions: Vec<SessionId> = self.sessions.keys().cloned().collect();
                    for session in &sessions {
                        self.send_to_host(session, HostRequest::Close);
                    }
                }
                // Answered when the hosts are gone: see
                // `quit_once_nothing_runs`.
                self.quitting.get_or_insert_default().push(request);
            }
            // Taken where a connection starts, and from nowhere else: see
            // `connection::serve_client`.
            ClientRequest::ComesFrom { .. } => {}
            ClientRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", *crate::SOFTWARE),
            ),
        }
    }

    /// Does what takes time for a request about repositories on a thread of
    /// its own, which answers with an event.
    pub(super) fn work(
        &mut self,
        request: Request,
        work: Work,
        job: impl FnOnce(&Repositories) -> Result<ServerReply, ErrorReply> + Send + 'static,
    ) {
        let repositories = Arc::clone(&self.repositories);
        self.away(request, work, move || job(&repositories));
    }

    /// Does what takes time for a request on a thread of its own, which
    /// answers with an event: what runs git, or touches the disk.
    fn away(
        &mut self,
        request: Request,
        work: Work,
        job: impl FnOnce() -> Result<ServerReply, ErrorReply> + Send + 'static,
    ) {
        let events = self.events.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let reply = job().unwrap_or_else(ServerReply::Error);
                let done = !matches!(reply, ServerReply::Error(_));
                // Whoever asked has its answer before the news it made.
                let _ = events.send(Event::Answer { request, reply });
                match work {
                    Work::Merges => {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    Work::Changes if done => {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    Work::ChangesAgents if done => {
                        let _ = events.send(Event::AgentsChanged);
                    }
                    _ => {}
                }
            });
        if let Err(error) = spawned {
            self.fail(
                request,
                ErrorCode::Failed,
                format!("failed to start a thread for the request: {error}"),
            );
        }
    }
}
