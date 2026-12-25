//! What the agents say of the limits of their accounts (ADR 0048).

use crate::wire;

/// How much of what its account may use an agent has left, as the agent
/// itself last said it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// [`crate::AgentInfo::name`].
    pub agent: String,
    /// Those the agent spoke of.
    pub limits: Vec<UsageLimit>,
    /// In a report: what changes each time the agent heard of its limits
    /// again. A report with the same mark as the one before from the same
    /// session says nothing new. Empty in what the daemon tells.
    pub mark: String,
    /// When the daemon was last told, in seconds since the Unix epoch. Not
    /// read in a report.
    pub told_at: i64,
}

/// One limit of an account: what may be used in a window of time.
#[derive(Clone, Copy, Debug, Default)]
pub struct UsageLimit {
    /// How long its window lasts, in minutes.
    pub minutes: u32,
    /// How much of it is used, in percent: from 0, and above 100 when more
    /// was used than it allows.
    pub used_percent: f64,
    /// When it starts again from nothing, in seconds since the Unix epoch;
    /// 0 when it was not said. Once it is past, nothing is known of what
    /// was used since.
    pub resets_at: i64,
}

impl UsageLimit {
    /// The window of five hours of Claude Code.
    pub const FIVE_HOURS: u32 = 5 * 60;
    /// A week.
    pub const WEEK: u32 = 7 * 24 * 60;

    /// How much is left, in percent, from 0 to 100, at `now`: all of it
    /// once the window has started again.
    pub fn left_percent(&self, now: i64) -> f64 {
        if self.is_over(now) {
            100.
        } else {
            (100. - self.used_percent).clamp(0., 100.)
        }
    }

    /// Its window started again since it was said, at `now`.
    pub fn is_over(&self, now: i64) -> bool {
        self.resets_at != 0 && self.resets_at <= now
    }
}

// The same number is the same limit, whatever its bits say of a sign or of
// a number that is none.
impl PartialEq for UsageLimit {
    fn eq(&self, other: &Self) -> bool {
        self.minutes == other.minutes
            && self.used_percent.to_bits() == other.used_percent.to_bits()
            && self.resets_at == other.resets_at
    }
}

impl Eq for UsageLimit {}

pub(crate) fn usage_to_wire(usage: &Usage) -> wire::Usage {
    wire::Usage {
        agent: usage.agent.clone(),
        limits: usage
            .limits
            .iter()
            .map(|limit| wire::UsageLimit {
                minutes: limit.minutes,
                used_percent: limit.used_percent,
                resets_at: limit.resets_at,
            })
            .collect(),
        mark: usage.mark.clone(),
        told_at: usage.told_at,
    }
}

/// A limit whose window has no length, or whose share is not a number, is
/// left out: nothing can be shown of it.
pub(crate) fn usage_from_wire(usage: wire::Usage) -> Usage {
    Usage {
        agent: usage.agent,
        limits: usage
            .limits
            .into_iter()
            .filter(|limit| limit.minutes > 0 && limit.used_percent.is_finite())
            .map(|limit| UsageLimit {
                minutes: limit.minutes,
                used_percent: limit.used_percent,
                resets_at: limit.resets_at,
            })
            .collect(),
        mark: usage.mark,
        told_at: usage.told_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_is_all_of_it_once_the_window_started_again() {
        let limit = UsageLimit {
            minutes: UsageLimit::FIVE_HOURS,
            used_percent: 22.,
            resets_at: 1_000,
        };
        assert!((limit.left_percent(999) - 78.).abs() < f64::EPSILON);
        assert!((limit.left_percent(1_000) - 100.).abs() < f64::EPSILON);
        let over = UsageLimit {
            used_percent: 130.,
            ..limit
        };
        assert!(over.left_percent(0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_limit_that_cannot_be_shown_is_left_out() {
        let usage = usage_from_wire(wire::Usage {
            agent: "claude".to_owned(),
            limits: vec![
                wire::UsageLimit {
                    minutes: 0,
                    used_percent: 3.,
                    resets_at: 0,
                },
                wire::UsageLimit {
                    minutes: UsageLimit::WEEK,
                    used_percent: f64::NAN,
                    resets_at: 0,
                },
                wire::UsageLimit {
                    minutes: UsageLimit::WEEK,
                    used_percent: 12.,
                    resets_at: 7,
                },
            ],
            mark: String::new(),
            told_at: 0,
        });
        assert_eq!(
            usage.limits,
            [UsageLimit {
                minutes: UsageLimit::WEEK,
                used_percent: 12.,
                resets_at: 7,
            }]
        );
    }
}
