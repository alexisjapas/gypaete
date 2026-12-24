//! When the eye of the icon blinks: once in a long while by itself, and
//! each time its menu is opened.
//!
//! This only says when to look at it again and how far its lids are closed
//! then. While the eye is at rest that is minutes away, and never while
//! nobody could see it blink.

use std::hash::{BuildHasher as _, RandomState};
use std::time::{Duration, Instant};

use gypaete_eye::Blink;

/// How long the eye stays open before it blinks by itself: some time
/// between these two, another one each time.
const SHORTEST: Duration = Duration::from_secs(2 * 60);
const LONGEST: Duration = Duration::from_secs(8 * 60);

/// How often the lids are looked at while they move: as often as most
/// screens show something else.
const FRAME: Duration = Duration::from_micros(16_667);

#[derive(Debug, Default)]
pub(crate) struct Blinks {
    /// The blink that goes on.
    blink: Option<Blink>,
    /// When the eye blinks next by itself. `None` while it does not: nobody
    /// would see it, or the user wants nothing that moves.
    next: Option<Instant>,
}

impl Blinks {
    /// Whether the eye is open and somewhere to be seen. Said after each
    /// thing that happens to the icon: an eye that did not blink by itself
    /// takes it up again.
    pub(crate) fn seen(&mut self, seen: bool, now: Instant) {
        if !seen {
            *self = Self::default();
        } else if self.next.is_none() {
            self.next = Some(now + a_while());
        }
    }

    /// The icon was clicked on. The eye that is not seen does nothing.
    pub(crate) fn clicked(&mut self, may_move: impl FnOnce() -> bool, now: Instant) {
        if self.next.is_some() {
            self.start(may_move, now);
        }
    }

    /// When the eye has to be looked at again, if nothing happens before.
    pub(crate) fn wakes(&self, now: Instant) -> Option<Instant> {
        match self.blink {
            Some(_) => Some(now + FRAME),
            None => self.next,
        }
    }

    /// How far the lids are closed, from 0 to 1. The eye begins to blink if
    /// it is time to, and if `may_move` says that the user lets it, which is
    /// only asked then.
    pub(crate) fn closed(&mut self, may_move: impl FnOnce() -> bool, now: Instant) -> f32 {
        if self.next.is_some_and(|next| next <= now) {
            self.start(may_move, now);
        }
        self.blink = self.blink.filter(|blink| !blink.is_over(now));
        self.blink.map_or(0., |blink| blink.closed(now))
    }

    fn start(&mut self, may_move: impl FnOnce() -> bool, now: Instant) {
        if may_move() {
            self.blink = Some(match self.blink {
                None => Blink::new(now),
                Some(blink) => blink.again(now),
            });
            self.next = Some(now + a_while());
        } else {
            // Not looked at again after a while: that would be a timer to
            // watch a setting. The next thing that happens to the icon
            // starts it again.
            *self = Self::default();
        }
    }
}

/// How long until the eye blinks by itself.
fn a_while() -> Duration {
    // The keys of the hashes of the standard library are random: enough for
    // an eye not to be a clock.
    let any = RandomState::new().hash_one(0_u8);
    let between = LONGEST - SHORTEST;
    #[expect(clippy::cast_possible_truncation)]
    let between = between.mul_f64(f64::from(any as u32) / f64::from(u32::MAX));
    SHORTEST + between
}

#[cfg(test)]
mod tests {
    use super::*;

    const YES: fn() -> bool = || true;
    const NO: fn() -> bool = || false;

    fn never_asked() -> bool {
        panic!("the settings are read only when the eye is about to blink")
    }

    /// Follows the eye from `now` until its lids are at rest, and returns
    /// when that is and how far they were closed at each look.
    fn follow(blinks: &mut Blinks, mut now: Instant) -> (Instant, Vec<f32>) {
        let mut closed = vec![blinks.closed(YES, now)];
        while blinks.blink.is_some() {
            now = blinks.wakes(now).expect("it goes on");
            closed.push(blinks.closed(YES, now));
            assert!(closed.len() < 100, "it never ends");
        }
        (now, closed)
    }

    #[test]
    fn the_eye_blinks_by_itself_once_in_a_long_while() {
        let start = Instant::now();
        let mut blinks = Blinks::default();
        assert_eq!(blinks.wakes(start), None);
        blinks.seen(true, start);

        let mut now = start;
        let mut waits = Vec::new();
        for _ in 0..20 {
            let next = blinks.wakes(now).expect("it blinks later");
            let wait = next - now;
            // Counted from the start of a blink, which is short.
            assert!(wait > SHORTEST - Duration::from_secs(1) && wait <= LONGEST);
            // Something that happens meanwhile changes nothing.
            blinks.seen(true, now + wait / 2);
            assert_eq!(blinks.closed(never_asked, now + wait / 2), 0.);
            assert_eq!(blinks.wakes(now + wait / 2), Some(next));

            let (over, closed) = follow(&mut blinks, next);
            assert!(closed.contains(&1.) && closed.last() == Some(&0.));
            assert!((20..40).contains(&closed.len()), "{}", closed.len());
            waits.push(wait);
            now = over;
        }
        // Not like a clock.
        waits.sort();
        assert!(waits[19] - waits[0] > Duration::from_secs(30), "{waits:?}");
    }

    #[test]
    fn a_click_makes_it_blink_at_once() {
        let start = Instant::now();
        let mut blinks = Blinks::default();
        blinks.seen(true, start);
        blinks.clicked(YES, start);
        let (over, closed) = follow(&mut blinks, start);
        assert!(closed.contains(&1.));
        assert!(over - start < Duration::from_millis(520), "{closed:?}");
        // It does not blink by itself right after.
        let next = blinks.wakes(over).expect("it blinks later");
        assert!(next - start >= SHORTEST);
    }

    #[test]
    fn an_eye_that_is_not_seen_wakes_nothing_up() {
        let start = Instant::now();
        let mut blinks = Blinks::default();
        blinks.seen(true, start);
        blinks.clicked(YES, start);
        blinks.seen(false, start + FRAME);
        assert_eq!(blinks.wakes(start + FRAME), None);
        blinks.clicked(never_asked, start + FRAME);
        assert_eq!(blinks.closed(never_asked, start + FRAME * 5), 0.);
        assert_eq!(blinks.wakes(start + FRAME * 5), None);
    }

    #[test]
    fn without_animations_it_stays_open_until_something_happens() {
        let start = Instant::now();
        let mut blinks = Blinks::default();
        blinks.seen(true, start);
        let next = blinks.wakes(start).expect("it would blink");
        assert_eq!(blinks.closed(NO, next), 0.);
        assert_eq!(blinks.wakes(next), None);
        blinks.seen(true, next);
        assert!(blinks.wakes(next).is_some());
        blinks.clicked(NO, next);
        assert_eq!(blinks.closed(never_asked, next), 0.);
        assert_eq!(blinks.wakes(next), None);
    }
}
