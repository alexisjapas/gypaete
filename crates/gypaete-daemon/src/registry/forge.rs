//! What clients ask about the pull requests of worktrees, and what is told
//! of them to the agents there.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gypaete_proto::{
    ErrorCode, ErrorReply, PullRequestRequest, ServerEvent, ServerReply, SessionId, WorktreeInfo,
};

use crate::followed::ToldFailure;
use crate::forge::{Following, ToTell};
use crate::messages::Topic;
use crate::updates::agent_of;

use super::requests::Work;
use super::{Event, Registry, Request};

/// A failure that an agent is told of once it is at rest.
pub(super) struct HeldFailure {
    session: SessionId,
    topic: Topic,
    failure: ToldFailure,
}

impl Registry {
    pub(super) fn about_pull_request(
        &mut self,
        request: Request,
        repository: String,
        name: String,
        asked: PullRequestRequest,
    ) {
        match asked {
            PullRequestRequest::Read => {
                let events = self.events.clone();
                self.work(request, Work::Reads, move |all| {
                    let (found, news) = all.read_pull_request(&repository, &name)?;
                    if news {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    Ok(ServerReply::PullRequest(found.map(Box::new)))
                });
            }
            PullRequestRequest::Open(open) => {
                let events = self.events.clone();
                self.work(request, Work::Changes, move |all| {
                    // The branch can be on the remote when the rest fails.
                    let pushed = || drop(events.send(Event::WorktreesChanged));
                    all.open_pull_request(&repository, &name, &open, pushed)
                        .map(|opened| ServerReply::PullRequest(Some(Box::new(opened))))
                });
            }
            PullRequestRequest::ReadLog { job } => self.work(request, Work::Reads, move |all| {
                all.read_check_log(&repository, &name, &job)
                    .map(ServerReply::CheckLog)
            }),
            PullRequestRequest::ReadDiscussions => {
                let events = self.events.clone();
                self.work(request, Work::Reads, move |all| {
                    let news = || drop(events.send(Event::WorktreesChanged));
                    all.read_discussions(&repository, &name, &news)
                        .map(ServerReply::Discussions)
                });
            }
            PullRequestRequest::TellCheck { .. } | PullRequestRequest::TellDiscussions { .. } => {
                self.look_up_what_to_tell(request, repository, name, asked);
            }
            PullRequestRequest::Prepare => self.work(request, Work::Reads, move |all| {
                all.prepare_pull_request(&repository, &name)
                    .map(|draft| ServerReply::PullRequestDraft(Box::new(draft)))
            }),
            PullRequestRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", *crate::SOFTWARE),
            ),
        }
    }

    /// Asks the forge, on a thread, for what an agent is to be told.
    fn look_up_what_to_tell(
        &mut self,
        request: Request,
        repository: String,
        name: String,
        asked: PullRequestRequest,
    ) {
        let events = self.events.clone();
        let all = Arc::clone(&self.repositories);
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let news = || drop(events.send(Event::WorktreesChanged));
                let to_tell = match asked {
                    PullRequestRequest::TellCheck { job } => {
                        all.tell_check(&repository, &name, &job, &news)
                    }
                    PullRequestRequest::TellDiscussions { ids } => {
                        all.tell_discussions(&repository, &name, &ids, &news)
                    }
                    _ => return,
                };
                let _ = events.send(Event::ToTell {
                    request: Some(request),
                    to_tell: Box::new(to_tell),
                });
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread for the request: {error}");
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    /// Asks the remotes, and the forge with them for the repositories that
    /// chose pull requests (ADR 0065).
    pub(super) fn fetch(&mut self, request: Request, repository: String, unless_within: u64) {
        let messages = &self.messages;
        self.failures
            .retain(|held| messages.holds(&held.session, held.topic));
        let following = Following {
            sessions: self.listed(),
            held: self
                .failures
                .iter()
                .map(|held| held.failure.clone())
                .collect(),
        };
        let events = self.events.clone();
        self.work(request, Work::Reads, move |all| {
            let age = Duration::from_secs(unless_within);
            let fetched = all.fetch(&repository, (!age.is_zero()).then_some(age), &following);
            // Some can have answered when another did not.
            if fetched.news {
                let _ = events.send(Event::WorktreesChanged);
            }
            for to_tell in fetched.to_tell {
                let _ = events.send(Event::ToTell {
                    request: None,
                    to_tell: Box::new(Ok(to_tell)),
                });
            }
            fetched.done.map(|()| ServerReply::Ok)
        });
    }

    /// Holds it for the agent of the worktree, until that one is at rest.
    /// What nobody asked for is told to nobody when there is no agent: it is
    /// found again with the next fetch.
    pub(super) fn tell_of_pull_request(
        &mut self,
        request: Option<Request>,
        to_tell: Result<ToTell, ErrorReply>,
    ) {
        let held = to_tell.and_then(|to_tell| self.hold_for_its_agent(to_tell));
        if let Some(request) = request {
            let reply = held.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
            self.reply(request, reply);
        }
    }

    fn hold_for_its_agent(&mut self, to_tell: ToTell) -> Result<(), ErrorReply> {
        let worktree = WorktreeInfo {
            repository: to_tell.repository,
            name: to_tell.worktree,
            ..WorktreeInfo::default()
        };
        let sessions = self.listed();
        let Some(agent) = agent_of(&worktree, to_tell.said_ready.as_ref(), &sessions) else {
            let why = format!(
                "no agent in {} can be told: start Claude Code there first",
                worktree.name
            );
            return Err(ErrorReply::new(ErrorCode::Failed, why));
        };
        // The same thing sent twice before the agent is at rest is told once.
        let mut hasher = DefaultHasher::new();
        (&to_tell.words, &to_tell.besides).hash(&mut hasher);
        let topic = Topic::PullRequest(hasher.finish());
        self.messages
            .post_with(&agent, topic, &to_tell.words, &to_tell.besides);
        if let Some(failure) = to_tell.failure {
            self.failures
                .retain(|held| held.session != agent || held.topic != topic);
            self.failures.push(HeldFailure {
                session: agent,
                topic,
                failure,
            });
        }
        Ok(())
    }

    /// This was written to an agent. When it is a failure, it is not told of
    /// it again.
    pub(super) fn told_of_pull_request(&mut self, session: &SessionId, topic: Topic) {
        let Some(index) = self
            .failures
            .iter()
            .position(|held| held.session == *session && held.topic == topic)
        else {
            return;
        };
        let held = self.failures.swap_remove(index);
        self.repositories.pull_requests.told(&held.failure);
        self.announce(&ServerEvent::WorktreesChanged, Vec::new());
    }
}
