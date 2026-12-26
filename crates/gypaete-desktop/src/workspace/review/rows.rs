//! What the question of a merge says of each worktree that is ready, as its
//! review in words does (ADR 0059): the first sentence of what changes for
//! the user, with who says it, then how many points there are to look at,
//! in gold, or that there is nothing to watch, and the pictures, in one line.

use gpui::{Div, div, prelude::*};
use gypaete_client::ReviewStep;

use super::super::End;
use super::super::Workspace;
use super::super::look::{Look, SMALL_TEXT_SIZE};
use super::super::questions::now_unix_ms;
use super::view::{mark, said};
use crate::drawn::Named as _;
use crate::places::Place;
use crate::review::{self, Facts, Page};
use crate::theme::Words as _;
use crate::zoom::px;

impl Workspace {
    /// The review in words of a worktree that is ready, as far as the window
    /// knows it without reading its changes.
    pub(in crate::workspace) fn page_of(&self, place: &Place) -> Option<Page> {
        if self.end_of(place) != Some(End::Ready) {
            return None;
        }
        let known = self.worktree(place)?;
        let readiness = known.readiness.as_ref()?;
        let waved = self.reviews.waved.get(place).cloned().unwrap_or_default();
        Some(review::page(&Facts {
            worktree: &place.worktree,
            head: &known.head,
            readiness,
            changes: None,
            review_off: !self.is_reviewed(&place.repository),
            now_unix_ms: now_unix_ms(),
            waved: &waved,
        }))
    }

    /// What the row of a worktree says of what is to look at, and whether
    /// it is gold.
    fn watch(&self, place: &Place, page: &Page) -> Option<(String, bool)> {
        let last = page.chips.last()?;
        let since = self
            .worktree(place)
            .and_then(|known| known.readiness.as_ref())
            .and_then(|readiness| readiness.review.as_ref())
            .filter(|review| matches!(review.step, ReviewStep::Running | ReviewStep::Returned))
            .map(|review| {
                let minutes = now_unix_ms().saturating_sub(review.since_unix_ms) / 60_000;
                match minutes {
                    0 => " · since less than a minute".to_owned(),
                    1 => " · since a minute".to_owned(),
                    _ => format!(" · since {minutes} minutes"),
                }
            })
            .filter(|_| page.points() == 0);
        // What was sent to its author is no longer to look at, as on the page.
        let sent = self.sent_points(place);
        let open: Vec<_> = page
            .to_look_at
            .iter()
            .filter(|point| !point.waved)
            .collect();
        let all_sent = !open.is_empty() && open.iter().all(|point| sent.contains(&point.key));
        let watch = if all_sent {
            match open.len() {
                1 => "1 point sent".to_owned(),
                count => format!("{count} points sent"),
            }
        } else {
            format!("{}{}", last.said.words, since.unwrap_or_default())
        };
        Some((watch, last.gold && !all_sent))
    }

    /// What the row of a worktree says of what is to look at.
    #[cfg(test)]
    pub(crate) fn watch_of(&self, place: &Place) -> Option<String> {
        let page = self.page_of(place)?;
        self.watch(place, &page).map(|(watch, _)| watch)
    }

    /// The row of a worktree that is ready in the question of its merge.
    pub(in crate::workspace) fn ready_row(&self, place: &Place, look: Look) -> Option<Div> {
        let page = self.page_of(place)?;
        let colors = look.colors;
        let first = page.first();
        let (watch, gold) = self.watch(place, &page)?;
        let name = place.worktree.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .text_size(SMALL_TEXT_SIZE)
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_color(colors.dim)
                        .child(mark(first.who, colors.dim).mt(px(2.)))
                        .child(
                            said(first.who, first.words)
                                .flex_1()
                                .min_w_0()
                                .line_clamp(2),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .ours()
                        .child(
                            div()
                                .named(&self.drawn, || format!("watch:{name}"))
                                .relative()
                                .flex_shrink_0()
                                .text_color(if gold { colors.gold_text } else { colors.dim })
                                .child(watch),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(colors.dim)
                                .child(format!("· {}", page.pictures_short)),
                        ),
                ),
        )
    }
}
