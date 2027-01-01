//! Which topics should merge without a conflict, for those the user starts
//! together by hand (ADR 0070). They are foreseen as for a batch of
//! auto-mode, and nothing is started on them here.
//!
//! What was foreseen is kept as long as the main branch does not move, so
//! that an agent is not asked the same twice. It is not on disk: a daemon
//! that starts asks again.

use std::collections::{BTreeSet, HashMap};

use gypaete_proto::{
    ErrorCode, ErrorReply, ForeseeTopics, ForeseenTopic, Foresight, ServerEvent, ServerReply,
    SessionId, StartSession, TopicForesight,
};

use super::{AutoDone, Registry, Request};
use crate::auto::batch::{self, Forecast};
use crate::auto::look::{Planned, Ready};

/// How many requests are told that this is their answer.
const MOST_MARKS: usize = 8;

/// What is known of the topics of a repository that could start together.
#[derive(Default)]
pub(super) struct Known {
    /// What tells the last request from those before.
    number: u64,
    marks: Vec<u64>,
    start: StartSession,
    /// A thread looks at which of them can go now.
    is_planning: bool,
    /// Those that can go now, in the order they were asked for.
    ready: Vec<Ready>,
    /// The files that work under way changed.
    taken: BTreeSet<String>,
    /// The session that foresees, and what it was asked.
    asked: Option<(SessionId, Asked)>,
    /// What was foreseen last, and of what.
    foreseen: Option<(Asked, Vec<Forecast>)>,
    /// The session that foresaw, which is closed once its turn ends.
    answered: Option<SessionId>,
    failure: String,
    /// What clients are told of each.
    told: Vec<TopicForesight>,
}

/// Topics, as they were at a commit of the main branch.
struct Asked {
    head: String,
    topics: Vec<Ready>,
}

impl Asked {
    /// Whether what is foreseen of it tells all there is to know of these.
    fn covers(&self, head: &str, topics: &[Ready]) -> bool {
        self.head == head && topics.iter().all(|topic| self.topics.contains(topic))
    }
}

impl Known {
    pub(super) fn described(&self) -> Foresight {
        let looking = self.is_planning || self.asked.is_some();
        Foresight {
            marks: self.marks.clone(),
            looking,
            failure: self.failure.clone(),
            topics: if looking {
                Vec::new()
            } else {
                self.told.clone()
            },
        }
    }

    fn fail(&mut self, why: impl Into<String>) {
        self.failure = why.into();
        self.told.clear();
    }

    /// Works out what clients are told, from what was foreseen.
    fn work_out(&mut self, most: usize) {
        let all = match &self.foreseen {
            Some((_, all)) => all.as_slice(),
            None => &[],
        };
        self.told = told(&self.ready, all, &self.taken, most);
    }
}

/// What there is to say of topics that can go, from what was `foreseen` of
/// them and maybe of others.
fn told(
    ready: &[Ready],
    foreseen: &[Forecast],
    taken: &BTreeSet<String>,
    most: usize,
) -> Vec<TopicForesight> {
    // One that was foreseen and cannot go any more has an agent, which may
    // not have changed a file yet.
    let others = foreseen
        .iter()
        .filter(|one| ready.iter().all(|topic| topic.name != one.name));
    let others = others.filter_map(|one| one.files.as_ref()).flatten();
    let taken: BTreeSet<String> = taken.iter().chain(others).cloned().collect();
    let forecasts: Vec<Forecast> = (ready.iter())
        .map(|topic| {
            let known = foreseen.iter().find(|one| one.name == topic.name);
            known.cloned().unwrap_or_else(|| Forecast {
                name: topic.name.clone(),
                files: None,
            })
        })
        .collect();
    // Whether an idea is to be worked on is for the user to say.
    let decided: Vec<Forecast> = (ready.iter().zip(&forecasts))
        .filter(|(topic, _)| !topic.is_idea)
        .map(|(_, forecast)| forecast.clone())
        .collect();
    let together = batch::next(&decided, &taken, most);
    (forecasts.iter())
        .map(|one| {
            let others = forecasts.iter().filter(|other| other.name != one.name);
            TopicForesight {
                name: one.name.clone(),
                together: together.contains(&one.name),
                unknown: one.files.is_none(),
                taken: one.is_held_by(&taken),
                shares_with: others
                    .filter(|other| one.shares_with(other))
                    .map(|other| other.name.clone())
                    .collect(),
            }
        })
        .collect()
}

/// Those of every repository.
pub(super) type Foresights = HashMap<String, Known>;

fn asked_of<'a>(
    all: &'a mut Foresights,
    session: &SessionId,
) -> Option<(&'a String, &'a mut Known)> {
    all.iter_mut()
        .find(|(_, known)| matches!(&known.asked, Some((id, _)) if id == session))
}

impl Registry {
    pub(super) fn foresee_for_the_user(
        &mut self,
        request: Request,
        repository: &str,
        asked: ForeseeTopics,
    ) {
        if self.quitting.is_some() {
            let why = "the daemon was asked to stop every session and to stop";
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        if asked.topics.is_empty() {
            self.fail(request, ErrorCode::Invalid, "no topic was named");
            return;
        }
        let known = self
            .autos
            .foresights
            .entry(repository.to_owned())
            .or_default();
        known.number += 1;
        let number = known.number;
        let busy = self.busy_worktrees(repository);
        let (of, topics) = (repository.to_owned(), asked.topics);
        let begun = self.aside_for_auto(repository, None, move |all| AutoDone::ToForesee {
            number,
            planned: all.topics_to_start(&of, &topics, &busy),
        });
        if let Err(why) = begun {
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        if let Some(known) = self.autos.foresights.get_mut(repository) {
            known.is_planning = true;
            known.start = asked.start;
            known.failure.clear();
            known.marks.push(asked.mark);
            let old = known.marks.len().saturating_sub(MOST_MARKS);
            known.marks.drain(..old);
        }
        self.reply(request, ServerReply::Ok);
        self.tell_foresight();
    }

    /// Takes which topics can go now, and has an agent say what they would
    /// change unless it is known.
    pub(super) fn take_to_foresee(
        &mut self,
        repository: &str,
        number: u64,
        planned: Result<Planned, ErrorReply>,
    ) {
        let most = self.autos.known.most_of(repository) as usize;
        let Some(known) = self.autos.foresights.get_mut(repository) else {
            return;
        };
        // Another was asked since, and its own answer follows.
        if known.number != number {
            return;
        }
        known.is_planning = false;
        let planned = match planned {
            Ok(planned) => planned,
            Err(error) => {
                known.fail(error.message);
                self.tell_foresight();
                return;
            }
        };
        known.ready.clone_from(&planned.ready);
        known.taken.clone_from(&planned.taken);
        let covers = |asked: &Asked| asked.covers(&planned.head, &planned.ready);
        let is_known = matches!(&known.foreseen, Some((asked, _)) if covers(asked));
        let is_asked = matches!(&known.asked, Some((_, asked)) if covers(asked));
        if is_known {
            known.work_out(most);
        } else if !is_asked {
            // What is being said of what changed is of no use.
            let old = known.asked.take();
            if let Some((id, _)) = old {
                self.close(&id);
            }
            self.ask_for_the_user(repository, planned);
        }
        self.tell_foresight();
    }

    fn ask_for_the_user(&mut self, repository: &str, planned: Planned) {
        let most = self.autos.known.most_of(repository) as usize;
        let is_limited = self.limited_until(super::Agent::Claude.name()).is_some();
        let Some(known) = self.autos.foresights.get_mut(repository) else {
            return;
        };
        known.foreseen = None;
        if planned.ready.len() < 2 {
            known.work_out(most);
            return;
        }
        if is_limited {
            known.fail("a limit of the subscription is nearly used up");
            return;
        }
        let env = known.start.env.clone();
        let started = self.launch_foreseer(&planned, env);
        let Some(known) = self.autos.foresights.get_mut(repository) else {
            return;
        };
        match started {
            Ok(id) => {
                let asked = Asked {
                    head: planned.head,
                    topics: planned.ready,
                };
                known.asked = Some((id, asked));
            }
            Err(why) => known.fail(format!("the agent that looks at it did not start: {why}")),
        }
    }

    /// Takes what the agent in `session` foresees, when it was asked for the
    /// user. Gives the topics back otherwise.
    pub(super) fn foreseen_for_the_user(
        &mut self,
        request: Request,
        session: &SessionId,
        topics: Vec<ForeseenTopic>,
    ) -> Option<Vec<ForeseenTopic>> {
        let Some((repository, known)) = asked_of(&mut self.autos.foresights, session) else {
            return Some(topics);
        };
        let most = self.autos.known.most_of(repository) as usize;
        let Some((id, asked)) = known.asked.take() else {
            return Some(topics);
        };
        match super::forecasts(&asked.topics, &topics) {
            Ok(forecasts) => {
                known.foreseen = Some((asked, forecasts));
                known.answered = Some(id);
                known.failure.clear();
                known.work_out(most);
                self.reply(request, ServerReply::Note(super::TAKEN.to_owned()));
                self.tell_foresight();
            }
            Err(why) => {
                known.asked = Some((id, asked));
                self.fail(request, ErrorCode::Invalid, why);
            }
        }
        None
    }

    /// The turn of the agent in `session` ended.
    pub(super) fn foresight_turn_ended(&mut self, session: &SessionId) {
        let mut all = self.autos.foresights.values_mut();
        let answered = all.find(|known| known.answered.as_ref() == Some(session));
        if let Some(known) = answered {
            known.answered = None;
            self.close(session);
            return;
        }
        let why = "the agent that looks at it ended its turn without saying it";
        self.foresight_failed(session, why);
    }

    /// The session, if it was to foresee, says nothing any more. It stays,
    /// for the user to read what it said.
    pub(super) fn foresight_failed(&mut self, session: &SessionId, why: &str) {
        if let Some((_, known)) = asked_of(&mut self.autos.foresights, session) {
            known.asked = None;
            known.fail(why);
            self.tell_foresight();
        }
    }

    /// Looks at whether those who were asked are still there.
    pub(super) fn look_at_foresights(&mut self) {
        let asked = self.autos.foresights.values();
        let asked = asked.filter_map(|known| known.asked.as_ref());
        let gone: Vec<SessionId> = asked
            .map(|(id, _)| id)
            .filter(|id| {
                let runs = (self.sessions.get(id)).is_some_and(|one| one.info.exit.is_none());
                !runs && self.starting.iter().all(|(_, starting, _)| starting != *id)
            })
            .cloned()
            .collect();
        for id in gone {
            self.foresight_failed(&id, "the agent that looks at it was stopped");
        }
    }

    /// The repository is not known any more.
    pub(super) fn forget_foresight(&mut self, repository: &str) {
        let known = self.autos.foresights.remove(repository);
        if let Some((id, _)) = known.and_then(|known| known.asked) {
            self.close(&id);
        }
    }

    fn tell_foresight(&mut self) {
        self.announce(&ServerEvent::WorktreesChanged, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(name: &str, is_idea: bool) -> Ready {
        Ready {
            name: name.to_owned(),
            title: name.to_owned(),
            branch: name.to_owned(),
            has_begun: false,
            is_idea,
        }
    }

    fn forecast(name: &str, files: &[&str]) -> Forecast {
        Forecast {
            name: name.to_owned(),
            files: Some(files.iter().map(|file| (*file).to_owned()).collect()),
        }
    }

    fn together(told: &[TopicForesight]) -> Vec<&str> {
        let all = told.iter().filter(|topic| topic.together);
        all.map(|topic| topic.name.as_str()).collect()
    }

    #[test]
    fn an_idea_is_in_no_set_and_what_it_shares_is_said() {
        let topics = [
            ready("idea", true),
            ready("one", false),
            ready("two", false),
        ];
        let foreseen = [
            forecast("idea", &["a.rs", "docs/guide.md"]),
            forecast("one", &["a.rs"]),
            forecast("two", &["b.rs", "docs/guide.md"]),
        ];
        let told = told(&topics, &foreseen, &BTreeSet::new(), 9);
        assert_eq!(together(&told), ["one", "two"]);
        assert_eq!(told[0].shares_with, ["one"]);
        assert_eq!(told[1].shares_with, ["idea"]);
        assert!(told[2].shares_with.is_empty());
        assert!(told.iter().all(|topic| !topic.taken && !topic.unknown));
    }

    #[test]
    fn one_that_was_just_started_holds_what_it_will_change() {
        let foreseen = [
            forecast("started", &["a.rs"]),
            forecast("one", &["a.rs"]),
            forecast("two", &["b.rs"]),
        ];
        let topics = [
            ready("one", false),
            ready("two", false),
            ready("new", false),
        ];
        let told = told(&topics, &foreseen, &BTreeSet::new(), 9);
        assert_eq!(together(&told), ["two"]);
        assert!(told[0].taken && !told[1].taken);
        // One that nothing was said of.
        assert!(told[2].unknown);
    }

    #[test]
    fn what_was_foreseen_is_of_use_until_the_main_branch_moves() {
        let asked = Asked {
            head: "aaaa".to_owned(),
            topics: vec![ready("one", false), ready("two", false)],
        };
        assert!(asked.covers("aaaa", &[ready("two", false)]));
        assert!(!asked.covers("bbbb", &[ready("two", false)]));
        assert!(!asked.covers("aaaa", &[ready("two", false), ready("new", false)]));
        // One that was begun meanwhile is not what was looked at.
        let begun = Ready {
            has_begun: true,
            ..ready("two", false)
        };
        assert!(!asked.covers("aaaa", &[begun]));
    }
}
