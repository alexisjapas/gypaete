//! What the agents say of the limits of their accounts (ADR 0048).
//!
//! It is the account that has limits, not the session: every agent of one
//! kind runs with the same account, and the one that spoke last is the one
//! that knows best. What is kept is the last thing said of each limit, in
//! memory only: an agent says it again with its next answer.

use std::collections::HashMap;

use gypaete_agents::KNOWN;
use gypaete_proto::{SessionId, Usage};

#[derive(Default)]
pub(crate) struct Usages {
    /// What is known of each agent's account, by the name of the agent.
    accounts: HashMap<String, Usage>,
    /// The mark of the last report of each session.
    marks: HashMap<SessionId, String>,
}

impl Usages {
    /// Takes in what the agent of `session` said, `now`, in seconds since
    /// the Unix epoch. Returns whether what is known changed: not when the
    /// session only said again what it said before, as an agent does when
    /// it shows its status line again without having heard anything new.
    pub(crate) fn report(&mut self, session: &SessionId, report: Usage, now: i64) -> bool {
        if report.limits.is_empty() || self.marks.get(session) == Some(&report.mark) {
            return false;
        }
        self.marks.insert(session.clone(), report.mark);
        let account = self
            .accounts
            .entry(report.agent.clone())
            .or_insert_with(|| Usage {
                agent: report.agent,
                ..Usage::default()
            });
        for limit in report.limits {
            match account
                .limits
                .iter_mut()
                .find(|known| known.minutes == limit.minutes)
            {
                Some(known) => *known = limit,
                None => account.limits.push(limit),
            }
        }
        account.limits.sort_by_key(|limit| limit.minutes);
        account.told_at = now;
        true
    }

    /// A session that is gone says nothing more.
    pub(crate) fn forget(&mut self, session: &SessionId) {
        self.marks.remove(session);
    }

    /// What is known, in the order the agents are listed in.
    pub(crate) fn list(&self) -> Vec<Usage> {
        KNOWN
            .iter()
            .filter_map(|known| self.accounts.get(known.name))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use gypaete_proto::UsageLimit;

    use super::*;

    fn said(agent: &str, mark: &str, limits: &[(u32, f64)]) -> Usage {
        Usage {
            agent: agent.to_owned(),
            limits: limits
                .iter()
                .map(|&(minutes, used_percent)| UsageLimit {
                    minutes,
                    used_percent,
                    resets_at: 1_000,
                })
                .collect(),
            mark: mark.to_owned(),
            told_at: 0,
        }
    }

    /// An agent, the shares used of its limits, and when it was told.
    type Used = (String, Vec<(u32, f64)>, i64);

    fn used(usages: &Usages) -> Vec<Used> {
        usages
            .list()
            .into_iter()
            .map(|usage| {
                let limits = usage
                    .limits
                    .iter()
                    .map(|limit| (limit.minutes, limit.used_percent))
                    .collect();
                (usage.agent, limits, usage.told_at)
            })
            .collect()
    }

    #[test]
    fn the_last_session_that_heard_something_new_is_the_one_shown() {
        let (one, two) = (SessionId::new("one"), SessionId::new("two"));
        let mut usages = Usages::default();
        assert!(usages.report(&one, said("claude", "a", &[(300, 20.), (10_080, 10.)]), 1));
        assert!(usages.report(&two, said("claude", "b", &[(300, 30.)]), 2));
        // The first session shows its line again, and has heard nothing
        // new: what it says is older than what the second one said.
        assert!(!usages.report(&one, said("claude", "a", &[(300, 20.), (10_080, 10.)]), 3));
        assert_eq!(
            used(&usages),
            [("claude".to_owned(), vec![(300, 30.), (10_080, 10.)], 2)]
        );
        assert!(usages.report(&one, said("claude", "c", &[(300, 31.)]), 4));
        assert_eq!(
            used(&usages),
            [("claude".to_owned(), vec![(300, 31.), (10_080, 10.)], 4)]
        );
    }

    #[test]
    fn each_agent_has_its_own_account_and_saying_nothing_changes_nothing() {
        let session = SessionId::new("one");
        let mut usages = Usages::default();
        assert!(!usages.report(&session, said("claude", "a", &[]), 1));
        assert!(usages.list().is_empty());
        assert!(usages.report(&SessionId::new("x"), said("codex", "a", &[(43_200, 4.)]), 1));
        assert!(usages.report(&session, said("claude", "a", &[(300, 5.)]), 2));
        let agents: Vec<String> = usages.list().into_iter().map(|usage| usage.agent).collect();
        assert_eq!(agents, ["claude", "codex"]);
        // A session that is closed and whose name comes again is news.
        usages.forget(&session);
        assert!(usages.report(&session, said("claude", "a", &[(300, 5.)]), 3));
    }
}
