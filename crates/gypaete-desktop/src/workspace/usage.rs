//! What is used of the subscription of each agent (ADR 0048): a bar under
//! the terminal, with a gauge for each agent the daemon knows something of,
//! and none when it knows nothing. A gauge fills with what is used, of the
//! limit that is the closest to its end; the pointer on it says all of them,
//! and how old that is.
//!
//! Nothing is asked for on a timer: what is shown is what the agents last
//! said. Only once the time of a limit comes does the window draw again, for
//! that limit to be shown as starting again, with nothing used.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{AnyElement, Context, Hsla, SharedString, Window, div, prelude::*};
use gypaete_client::{AgentInfo, Usage, UsageLimit};

use super::Workspace;
use super::look::{Look, Tip};
use crate::drawn::Named as _;
use crate::theme::Words as _;
use crate::zoom::{Px, px};

/// How high the bar is, and how wide a gauge is.
const HEIGHT: Px = Px(26.);
const GAUGE: Px = Px(64.);

/// The time, in seconds since the Unix epoch.
pub(super) fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    })
}

/// How much of a limit is used, in percent, from 0 to 100, at `now`: nothing
/// once its window has started again.
fn used_percent(limit: &UsageLimit, now: i64) -> f64 {
    if limit.is_over(now) {
        0.
    } else {
        limit.used_percent.clamp(0., 100.)
    }
}

/// The limit of which the most is used at `now`, the closest to its end: of
/// two that have as much, the shorter one, which comes back first.
fn tightest(usage: &Usage, now: i64) -> Option<&UsageLimit> {
    usage.limits.iter().max_by(|one, other| {
        used_percent(one, now)
            .total_cmp(&used_percent(other, now))
            .then(other.minutes.cmp(&one.minutes))
    })
}

/// What a window of time is called, short and in full.
fn window_names(minutes: u32) -> (String, String) {
    match minutes {
        UsageLimit::FIVE_HOURS => ("5 h".to_owned(), "5 hours".to_owned()),
        UsageLimit::WEEK => ("week".to_owned(), "Week".to_owned()),
        minutes if minutes % (24 * 60) == 0 => {
            let days = minutes / (24 * 60);
            (format!("{days} d"), format!("{days} days"))
        }
        minutes if minutes % 60 == 0 => {
            let hours = minutes / 60;
            (format!("{hours} h"), format!("{hours} hours"))
        }
        minutes => (format!("{minutes} min"), format!("{minutes} minutes")),
    }
}

/// How long it is until `seconds` have gone, or since they went, as short
/// as it can be said.
pub(super) fn span(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    match (minutes, minutes / 60, minutes / 60 / 24) {
        (0, ..) => "less than a minute".to_owned(),
        (minutes, 0, _) => format!("{minutes} min"),
        (_, hours, 0) => format!("{hours} h"),
        (_, _, 1) => "1 day".to_owned(),
        (_, _, days) => format!("{days} days"),
    }
}

/// A share, as a person reads it: rounded down, so that a share just below
/// the limit is not shown as all of it, and a little is not shown as nothing.
fn percent(share: f64) -> String {
    let shown = if share > 0. && share < 1. {
        1.
    } else {
        share.floor()
    };
    format!("{shown:.0}%")
}

/// What the pointer on the gauge of an agent says: each of its limits,
/// and how long ago it was said.
fn in_words(label: &str, usage: &Usage, now: i64) -> String {
    let mut lines = vec![label.to_owned()];
    for limit in &usage.limits {
        let (_, name) = window_names(limit.minutes);
        let line = if limit.is_over(now) {
            format!("{name}: started again since, nothing used")
        } else if limit.resets_at == 0 {
            format!("{name}: {} used", percent(used_percent(limit, now)))
        } else {
            format!(
                "{name}: {} used, starts again in {}",
                percent(used_percent(limit, now)),
                span(limit.resets_at - now)
            )
        };
        lines.push(line);
    }
    lines.push(match now - usage.told_at {
        ..60 => "Said just now".to_owned(),
        ago => format!("Said {} ago", span(ago)),
    });
    lines.join("\n")
}

/// The name of an agent, as the daemon lists it.
fn label_of(agents: &[AgentInfo], name: &str) -> String {
    agents
        .iter()
        .find(|agent| agent.name == name)
        .map_or_else(|| name.to_owned(), |agent| agent.label.clone())
}

impl Workspace {
    /// The bar under the terminal, when something is known of the limits of
    /// an agent.
    pub(super) fn usage_bar(&self, look: Look) -> Option<AnyElement> {
        if self.usage.iter().all(|usage| usage.limits.is_empty()) {
            return None;
        }
        let colors = look.colors;
        let now = now();
        let gauges = self.usage.iter().filter_map(|usage| {
            let limit = tightest(usage, now)?;
            let color = colors
                .agent(&usage.agent)
                .map_or(colors.dim_on_stone, |agent| agent.full);
            let used = used_percent(limit, now);
            let (short, _) = window_names(limit.minutes);
            let label = label_of(&self.agents, &usage.agent);
            Some(
                div()
                    .id(SharedString::from(format!("usage-{}", usage.agent)))
                    .named(&self.drawn, || format!("usage-{}", usage.agent))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h_full()
                    .tooltip(Tip::of(in_words(&label, usage, now), look))
                    .child(div().w(px(3.)).h(px(14.)).rounded(px(1.5)).bg(color))
                    .child(div().ours().child(short))
                    .child(gauge(used, color, colors.line_on_stone))
                    .child(
                        div()
                            .text_color(colors.text)
                            .child(SharedString::from(format!("{} used", percent(used)))),
                    ),
            )
        });
        Some(
            div()
                .id("usage")
                .flex_shrink_0()
                .h(HEIGHT)
                .flex()
                .justify_end()
                .items_center()
                .gap(px(24.))
                .px(px(18.))
                .border_t_1()
                .border_color(colors.line)
                .bg(colors.background)
                .text_size(px(14.))
                .text_color(colors.dim_on_stone)
                .children(gauges)
                .into_any_element(),
        )
    }

    /// Draws the window again when the first limit that is known starts
    /// again, and only then: it is then shown with nothing used.
    pub(super) fn redraw_at_the_next_reset(&mut self, cx: &mut Context<Self>) {
        let now = now();
        let next = self
            .usage
            .iter()
            .flat_map(|usage| &usage.limits)
            .map(|limit| limit.resets_at)
            .filter(|at| *at > now)
            .min();
        self.next_reset = next.map(|at| {
            let wait = Duration::from_secs(u64::try_from(at - now).unwrap_or(0));
            let later = cx.background_executor().timer(wait);
            cx.spawn(async move |this, cx| {
                later.await;
                let _ = this.update(cx, |this, cx| {
                    this.next_reset = None;
                    this.redraw_at_the_next_reset(cx);
                    cx.notify();
                });
            })
        });
    }

    /// Asks the daemon again for the agents that can be started by their
    /// name, away from the UI thread: which are installed, and which the
    /// user wants offered. One question at a time, as for the worktrees.
    /// Asks the daemon what the agents last said of their limits.
    pub(super) fn list_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing_usage {
            self.listing_usage_again = true;
            return;
        }
        self.listing_usage = true;
        let listing = cx.background_spawn(async move { client.list_usage() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing_usage = false;
                // A daemon older than this window knows nothing of them:
                // nothing is shown.
                this.usage = listed.unwrap_or_default();
                this.redraw_at_the_next_reset(cx);
                if std::mem::take(&mut this.listing_usage_again) {
                    this.list_usage(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// A thin line, of which the color of the agent fills what is used.
fn gauge(used: f64, color: Hsla, track: Hsla) -> impl IntoElement {
    let filled = GAUGE * (used / 100.).clamp(0., 1.) as f32;
    div()
        .relative()
        .w(GAUGE)
        .h(px(4.))
        .rounded(px(2.))
        .bg(track)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(filled)
                .rounded(px(2.))
                .bg(color),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(minutes: u32, used_percent: f64, resets_at: i64) -> UsageLimit {
        UsageLimit {
            minutes,
            used_percent,
            resets_at,
        }
    }

    #[test]
    fn the_limit_closest_to_its_end_is_the_one_shown() {
        let mut usage = Usage {
            agent: "claude".to_owned(),
            limits: vec![limit(300, 22., 2_000), limit(10_080, 60., 9_000)],
            mark: String::new(),
            told_at: 1_000,
        };
        assert_eq!(tightest(&usage, 1_000).map(|l| l.minutes), Some(10_080));
        usage.limits[0].used_percent = 70.;
        assert_eq!(tightest(&usage, 1_000).map(|l| l.minutes), Some(300));
        // Once the five hours started again, nothing of them is used.
        assert_eq!(tightest(&usage, 2_000).map(|l| l.minutes), Some(10_080));
    }

    #[test]
    fn the_pointer_says_every_limit_and_how_old_it_is() {
        let usage = Usage {
            agent: "claude".to_owned(),
            limits: vec![limit(300, 22., 1_000 + 2 * 3600), limit(10_080, 12.4, 0)],
            mark: String::new(),
            told_at: 1_000 - 12 * 60,
        };
        assert_eq!(
            in_words("Claude Code", &usage, 1_000),
            "Claude Code\n5 hours: 22% used, starts again in 2 h\nWeek: 12% used\nSaid 12 min ago"
        );
        assert_eq!(
            in_words("Claude Code", &usage, 1_000 + 3 * 3600),
            "Claude Code\n5 hours: started again since, nothing used\nWeek: 12% used\n\
             Said 3 h ago"
        );
        assert_eq!(percent(0.4), "1%");
        assert_eq!(percent(99.6), "99%");
        assert_eq!(percent(100.), "100%");
        assert_eq!(percent(0.), "0%");
        assert_eq!(window_names(43_200).0, "30 d");
    }
}
