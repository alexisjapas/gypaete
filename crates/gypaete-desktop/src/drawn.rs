//! Where the parts of the window were last drawn, by name.
//!
//! The tests click on what the window shows: a tab, the line of a place, a
//! button. Where each is depends on the names of the others and on the
//! font, so the window tells where it drew them rather than the tests
//! guessing. Outside of the tests nothing is recorded, and nothing is added
//! to what is drawn.

#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::rc::Rc;

use gpui::ParentElement;
#[cfg(test)]
use gpui::{Bounds, Pixels, Styled as _, canvas};

/// The record of one window.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct Drawn(Rc<RefCell<HashMap<String, Bounds<Pixels>>>>);

/// The record of one window: nothing, outside of the tests.
#[cfg(not(test))]
#[derive(Clone, Default)]
pub(crate) struct Drawn {}

impl Drawn {
    /// Forgets everything, before a frame is drawn: what is no longer
    /// shown is no longer anywhere.
    pub(crate) fn clear(&self) {
        #[cfg(test)]
        self.0.borrow_mut().clear();
    }

    /// Where the part called `name` was drawn in the last frame, if it
    /// was.
    #[cfg(test)]
    pub(crate) fn at(&self, name: &str) -> Option<Bounds<Pixels>> {
        self.0.borrow().get(name).copied()
    }

    /// Everything that was drawn in the last frame.
    #[cfg(test)]
    pub(crate) fn all(&self) -> Vec<(String, Bounds<Pixels>)> {
        let all = self.0.borrow();
        all.iter().map(|(name, at)| (name.clone(), *at)).collect()
    }
}

/// Something that is drawn, and that the tests can ask about by a name.
pub(crate) trait Named: Sized {
    /// Records where this is drawn under `name`.
    fn named(self, drawn: &Drawn, name: impl FnOnce() -> String) -> Self;
}

impl<E: ParentElement> Named for E {
    #[cfg(test)]
    fn named(self, drawn: &Drawn, name: impl FnOnce() -> String) -> Self {
        let (drawn, name) = (drawn.clone(), name());
        // Laid over the element, of its size, and drawing nothing.
        self.child(
            canvas(
                move |bounds, _, _| {
                    drawn.0.borrow_mut().insert(name, bounds);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    #[cfg(not(test))]
    fn named(self, _: &Drawn, _: impl FnOnce() -> String) -> Self {
        self
    }
}
