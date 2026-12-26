//! Where the line of a worktree that was merged or removed falls: over the
//! list, down to the line that is above what adds a repository. What is
//! seen there is in [`crate::feast`].
//!
//! Nothing waits for it. It is drawn over the list and is nothing to the
//! pointer: a click there is for what is under it. The window is drawn
//! again while it plays, as it is while an agent works, and nothing wakes
//! up once it is over.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasher as _, RandomState};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, FontWeight, Hsla, Pixels, Point, SharedString, canvas, div, fill,
    point, prelude::*,
};
use gypaete_term::Rgb;

use super::Workspace;
use super::folded::SMALL_MARK;
use super::look::{Look, small_said};
use crate::feast::{Dot, Fallen, Paint, Scene};
use crate::marks::MARK;
use crate::places::Place;
use crate::status::Mark;
use crate::terminal_element::to_hsla;
use crate::theme::{Colors, Theme};
use crate::voices::Voices;
use crate::zoom::{self, Px, px};

/// With less room than this under the top of the list, the head of the bird
/// would be cut: nothing falls.
const LEAST_ROOM: Px = Px(48.);
/// How high the line under the list is. What lies there covers it: the line
/// around the bones and the feet of the bird is one pixel lower than they
/// are.
pub(super) const GROUND: Px = Px(1.);

/// What the line of a worktree says.
#[derive(Clone)]
struct Words {
    name: SharedString,
    badge: Option<Voices>,
    mark: Option<Mark>,
}

/// Where a line is, and what it says.
type Line = (Bounds<Pixels>, Words);

/// The lines of the worktrees where they were last drawn, and what plays.
#[derive(Default)]
pub(super) struct Bones {
    seen: Rc<RefCell<HashMap<Place, Line>>>,
    /// The room under the top of the list.
    room: Rc<Cell<Bounds<Pixels>>>,
    /// The worktrees that are being merged or removed, and whether that is
    /// done: their lines fall once they are not in the list any more.
    leaving: HashMap<Place, bool>,
    playing: Option<Playing>,
    /// The visit of the bird a test asks for, instead of any.
    #[cfg(test)]
    pub(super) visit: Option<u16>,
}

struct Playing {
    scene: Scene,
    since: Instant,
    /// What the lines that fell said, in the order they did.
    words: Vec<Words>,
    folded: bool,
}

impl Bones {
    /// Where the list was last drawn.
    pub(super) fn list(&self) -> Bounds<Pixels> {
        self.room.get()
    }

    /// Where the line of a worktree was last drawn.
    pub(super) fn line(&self, place: &Place) -> Option<Bounds<Pixels>> {
        self.seen.borrow().get(place).map(|(bounds, _)| *bounds)
    }

    /// A worktree is being merged or removed.
    pub(super) fn leaves(&mut self, place: Place) {
        self.leaving.insert(place, false);
    }

    /// It was, or it could not be.
    pub(super) fn left(&mut self, place: Place, done: bool) {
        if done {
            self.leaving.insert(place, true);
        } else {
            self.leaving.remove(&place);
        }
    }

    /// A worktree is among those that are being merged: its line is
    /// remembered, for it to fall if it is told that it was.
    pub(super) fn may_leave(&mut self, place: Place) {
        self.leaving.entry(place).or_insert(false);
    }

    /// They were not merged after all, unless it was told that they were.
    pub(super) fn stays(&mut self, place: &Place) {
        if self.leaving.get(place) == Some(&false) {
            self.leaving.remove(place);
        }
    }

    /// Records where a line is drawn: over it, of its size, and drawing
    /// nothing.
    fn note(&self, place: &Place, words: Words) -> impl IntoElement + use<> {
        let (seen, place) = (self.seen.clone(), place.clone());
        canvas(
            move |bounds, _, _| {
                seen.borrow_mut().insert(place, (bounds, words));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    /// Makes a line fall from where it was last drawn.
    fn fall(&mut self, (line, words): Line, folded: bool, now: Instant) {
        let mut room = self.room.get();
        room.size.height -= GROUND.on_screen();
        if room.size.height < LEAST_ROOM || room.size.width <= px(0.) {
            return;
        }
        // No two visits are the same.
        let seed = RandomState::new().hash_one(now) as u16;
        #[cfg(test)]
        let seed = self.visit.unwrap_or(seed);
        let playing = self.playing.get_or_insert_with(|| {
            let (wide, high) = (room.size.width, room.size.height);
            Playing {
                scene: Scene::new(seed, unzoomed(wide), unzoomed(high)),
                since: now,
                words: Vec::new(),
                folded,
            }
        });
        let whole = |length: Pixels| unzoomed(length).round();
        // Counted from the ground: the window may have had another height when
        // the first one fell. A line that was out of sight falls from the edge
        // it was behind.
        let (_, high) = playing.scene.size();
        let up = whole(room.bottom() - line.top());
        let (least, most) = (whole(line.size.height), high + whole(line.size.height));
        let line = Fallen {
            left: whole(line.left() - room.left()),
            top: high - up.clamp(least, most.max(least)),
            wide: whole(line.size.width),
            high: least,
        };
        let at = now.duration_since(playing.since).as_secs_f64();
        playing.scene.fall(line, at);
        playing.words.push(words);
    }
}

/// A size of the window as one of the scene, which knows nothing of the
/// zoom: it is drawn with it.
fn unzoomed(length: Pixels) -> f64 {
    zoom::without(length).as_f32().into()
}

impl Workspace {
    /// Records where the line of a worktree is drawn and what it says, for
    /// it to fall from there.
    pub(super) fn note_line(
        &self,
        place: &Place,
        name: &str,
        badge: Option<&Voices>,
        mark: Option<Mark>,
    ) -> Option<impl IntoElement + use<>> {
        let words = place.is_attached().then(|| Words {
            name: SharedString::from(name.to_owned()),
            badge: badge.cloned(),
            mark,
        })?;
        Some(self.bones.note(place, words))
    }

    /// Whether the line of a place is in the list.
    fn is_listed(&self, place: &Place) -> bool {
        self.worktree(place).is_some() || self.sessions.iter().any(|tab| place.holds(tab))
    }

    /// Makes the lines fall of the worktrees that were merged or removed and
    /// that left the list since the last frame, and forgets what is over.
    pub(super) fn drop_what_left(&mut self, look: Look, cx: &App) {
        let now = cx.background_executor().now();
        let mut bones = std::mem::take(&mut self.bones);
        // The bones are not where they were in a list of another shape.
        bones.playing = bones.playing.filter(|playing| {
            let at = now.duration_since(playing.since).as_secs_f64();
            look.moves && playing.folded == look.folded && !playing.scene.is_over(at)
        });
        let fallen: Vec<Place> = bones
            .leaving
            .iter()
            .filter(|(place, done)| **done && !self.is_listed(place))
            .map(|(place, _)| place.clone())
            .collect();
        for place in fallen {
            bones.leaving.remove(&place);
            let line = bones.seen.borrow_mut().remove(&place);
            if let Some(line) = line.filter(|_| look.moves) {
                bones.fall(line, look.folded, now);
            }
        }
        bones
            .seen
            .borrow_mut()
            .retain(|place, _| bones.leaving.contains_key(place) || self.is_listed(place));
        self.bones = bones;
    }

    /// What falls, over the list. It is drawn again for its next picture,
    /// as what turns is.
    pub(super) fn draw_bones(&self, look: Look, cx: &App) -> impl IntoElement + use<> {
        let room = self.bones.room.clone();
        let over = div().absolute().inset_0().overflow_hidden();
        let Some(playing) = &self.bones.playing else {
            let nothing = canvas(move |bounds, _, _| room.set(bounds), |_, (), _, _| {});
            return over.child(nothing.size_full());
        };
        self.turns.set(true);
        let now = cx.background_executor().now();
        let at = now.duration_since(playing.since).as_secs_f64();
        let falling = playing.scene.falling(at).filter_map(|(index, line)| {
            let words = playing.words.get(index)?;
            // One that has no tab has a ring, as in the list.
            let side = if look.folded { SMALL_MARK } else { MARK };
            let mark = self.mark_of_line(side, words.mark, true, look.colors.on_accent, look);
            Some(falling_line(line, words, mark, look))
        });
        let falling: Vec<_> = falling.collect();
        let picture = playing.scene.picture(at);
        let (theme, colors) = (look.theme, look.colors);
        let bones = canvas(
            move |bounds, _, _| room.set(bounds),
            move |bounds, (), window, _| {
                let ground = point(bounds.left(), bounds.bottom() - GROUND);
                let scale = window.scale_factor();
                for dot in picture {
                    let color = color_of(dot.paint, theme, &colors);
                    window.paint_quad(fill(on_screen(dot, ground, scale), color));
                }
            },
        );
        over.child(bones.size_full()).children(falling)
    }

    /// Whether something falls, or is being eaten.
    #[cfg(test)]
    pub(crate) fn has_bones(&self) -> bool {
        self.bones.playing.is_some()
    }
}

/// Where a part of the picture is on the screen, to the pixel: two that touch
/// each other end and begin at the same one, whatever the zoom is.
fn on_screen(dot: Dot, ground: Point<Pixels>, scale: f32) -> Bounds<Pixels> {
    let at = |left: i32, top: i32| {
        let place = ground + point(zoom::exactly(left as f32), zoom::exactly(top as f32));
        place.map(|length| (length * scale).round() / scale)
    };
    Bounds::from_corners(
        at(dot.left, dot.top),
        at(dot.left + dot.wide, dot.top + dot.high),
    )
}

/// A line on its way down: what it was, in the color of what is chosen.
fn falling_line(line: Fallen, words: &Words, mark: AnyElement, look: Look) -> AnyElement {
    let colors = look.colors;
    let line = div()
        .absolute()
        .left(zoom::exactly(line.left as f32))
        .top(zoom::exactly(line.top as f32))
        .w(zoom::exactly(line.wide as f32))
        .h(zoom::exactly(line.high as f32))
        .overflow_hidden()
        .flex()
        .rounded(px(if look.folded { 4. } else { 6. }))
        .bg(colors.accent)
        .text_color(colors.on_accent);
    if look.folded {
        return line
            .items_center()
            .justify_center()
            .child(mark)
            .into_any_element();
    }
    let name = div()
        .truncate()
        .font_weight(FontWeight::BOLD)
        .child(words.name.clone());
    let badge = words
        .badge
        .clone()
        .map(|badge| small_said(badge).truncate());
    line.items_start()
        .gap(px(9.))
        .px(px(10.))
        .py(px(5.))
        .child(div().flex_shrink_0().pt(px(2.)).child(mark))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(name)
                .children(badge),
        )
        .into_any_element()
}

/// The colors of the bird are its own, in both themes. The dark one has a
/// pale line around it, and nothing in it as dark as the stone.
fn color_of(paint: Paint, theme: Theme, colors: &Colors) -> Hsla {
    let is_dark = theme == Theme::Dark;
    to_hsla(Rgb::from_hex(match paint {
        Paint::Piece => return colors.accent,
        Paint::Outline if is_dark => 0x8a_73_7c,
        Paint::Outline => 0x24_16_20,
        Paint::Dust if is_dark => 0x7b_66_70,
        Paint::Dust => 0xa8_97_8f,
        Paint::Mask if is_dark => 0x34_22_2d,
        Paint::Mask => 0x1c_10_17,
        Paint::Line if is_dark => 0x2a_1a_24,
        Paint::Line => 0x24_16_20,
        Paint::Cream => 0xf0_dd_b8,
        Paint::CreamShade => 0xd9_b9_8a,
        Paint::Rust => 0xcf_7a_3d,
        Paint::RustShade => 0xa9_57_2a,
        Paint::RustLight => 0xe3_9a_58,
        Paint::Breast => 0xea_c5_92,
        Paint::BreastShade => 0xcf_9d_61,
        Paint::Slate => 0x45_3b_4a,
        Paint::SlateDark => 0x2f_26_34,
        Paint::SlateLight => 0xa3_9a_a8,
        Paint::Horn => 0xa7_9c_a3,
        Paint::HornShade => 0x6d_63_6b,
        Paint::Ring => 0xe3_20_2f,
        Paint::RingShade => 0x8c_18_26,
        Paint::RingKeen => 0xff_4a_3d,
        Paint::Iris => 0xff_e9_a8,
        Paint::Bone => 0xfb_f1_dc,
        Paint::BoneShade => 0xd8_c4_a0,
        Paint::Mouth => 0x8d_3a_4a,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_touches_in_the_picture_touches_on_the_screen() {
        let dot = |left, top| Dot {
            left,
            top,
            wide: 1,
            high: 1,
            paint: Paint::Bone,
        };
        let ground = point(gpui::px(12.), gpui::px(503.));
        for percent in [50, 67, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300] {
            for scale in [1., 1.25, 1.5, 2.] {
                for index in -40..40 {
                    let one = zoom::at(percent, || on_screen(dot(index, index), ground, scale));
                    let next = zoom::at(percent, || {
                        on_screen(dot(index + 1, index + 1), ground, scale)
                    });
                    let apart = next.origin - one.bottom_right();
                    let most = apart.x.abs().max(apart.y.abs());
                    assert!(most < gpui::px(0.001), "{percent}% at {scale}: {apart:?}");
                }
            }
        }
        let twice = zoom::at(200, || on_screen(dot(3, -5), ground, 1.));
        assert_eq!(twice.origin, point(gpui::px(18.), gpui::px(493.)));
        assert_eq!(twice.size, gpui::size(gpui::px(2.), gpui::px(2.)));
    }
}
