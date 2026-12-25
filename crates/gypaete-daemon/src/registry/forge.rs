//! What clients ask about the pull requests of worktrees, and what is told
//! of them to the agents there.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;
use std::thread;

use gypaete_proto::{ErrorCode, ErrorReply, PullRequestRequest, ServerReply, WorktreeInfo};

use crate::forge::ToTell;
use crate::messages::Topic;
use crate::updates::agent_of;

use super::requests::Work;
use super::{Event, Registry, Request};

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
            PullRequestRequest::ReadDiscussions => self.work(request, Work::Reads, move |all| {
                all.read_discussions(&repository, &name)
                    .map(ServerReply::Discussions)
            }),
            PullRequestRequest::TellCheck { .. } | PullRequestRequest::TellDiscussions { .. } => {
                self.look_up_what_to_tell(request, repository, name, asked);
            }
            PullRequestRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", crate::SOFTWARE),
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
                let to_tell = match asked {
                    PullRequestRequest::TellCheck { job } => {
                        all.tell_check(&repository, &name, &job)
                    }
                    PullRequestRequest::TellDiscussions { ids } => {
                        all.tell_discussions(&repository, &name, &ids)
                    }
                    _ => return,
                };
                let _ = events.send(Event::ToTell {
                    request,
                    to_tell: Box::new(to_tell),
                });
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread for the request: {error}");
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    /// Holds it for the agent of the worktree, until that one is at rest.
    pub(super) fn tell_of_pull_request(
        &mut self,
        request: Request,
        to_tell: Result<ToTell, ErrorReply>,
    ) {
        let to_tell = match to_tell {
            Ok(to_tell) => to_tell,
            Err(error) => return self.reply(request, ServerReply::Error(error)),
        };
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
            self.fail(request, ErrorCode::Failed, why);
            return;
        };
        // The same thing sent twice before the agent is at rest is told once.
        let mut hasher = DefaultHasher::new();
        (&to_tell.words, &to_tell.besides).hash(&mut hasher);
        let topic = Topic::PullRequest(hasher.finish());
        self.messages
            .post_with(&agent, topic, &to_tell.words, &to_tell.besides);
        self.reply(request, ServerReply::Ok);
    }
}
