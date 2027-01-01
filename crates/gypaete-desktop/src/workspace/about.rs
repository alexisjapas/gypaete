//! Which version of Gypaete the window is: its number under the list, and
//! the commit it was built from where there is room to say it. That the
//! daemon is of another build is said under the list, not here.

use gpui::{ClickEvent, ClipboardItem, Context, Div, Stateful, div, prelude::*};
use gypaete_client::software::{Release, Version};

use super::Workspace;
use super::look::{Look, Tip, small};
use crate::drawn::Named as _;
use crate::zoom::px;

/// The number alone, as it is under the list.
pub(super) fn number() -> String {
    Version::HERE.to_string()
}

/// What is copied: what tells one build from another when something is
/// reported.
pub(super) fn in_full() -> String {
    format!("Gypaete {}", Release::here())
}

impl Workspace {
    /// The number under the list. A click copies the full version.
    pub(super) fn version_number(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id("version")
            .named(&self.drawn, || "version".to_owned())
            .flex_shrink_0()
            .cursor_pointer()
            .hover(move |style| style.text_color(colors.title_on_stone))
            .tooltip(Tip::of(format!("{}. Click to copy.", in_full()), look))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| copy(cx)))
            .child(small(number()))
    }

    /// The full version, at the end of the settings.
    pub(super) fn version_line(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id("version-in-full")
            .named(&self.drawn, || "version-in-full".to_owned())
            .cursor_pointer()
            .text_color(colors.dim)
            .hover(move |style| style.text_color(colors.text))
            .tooltip(Tip::ours("Click to copy".to_owned(), look))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| copy(cx)))
            .py(px(2.))
            .child(small(in_full()))
    }
}

fn copy<T>(cx: &mut Context<T>) {
    cx.write_to_clipboard(ClipboardItem::new_string(in_full()));
}
