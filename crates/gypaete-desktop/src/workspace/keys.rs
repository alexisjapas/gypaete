//! What the keys do in the window, before the terminal that is shown has
//! them.

use gpui::{Context, Focusable as _, KeyDownEvent, Window};

use super::{Said, Workspace};
use crate::menu::Runs;
use crate::split::Zone;
use crate::task_prompt::Outcome;
use crate::zoom;

impl Workspace {
    /// The keys of the window itself, taken before the terminal sees them.
    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_an_act();
        // The zoom is for whatever has the keys.
        if let Some(step) = zoom::Step::of(&event.keystroke) {
            zoom::zoom(step, cx);
            cx.stop_propagation();
            return;
        }
        if self.dictation_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.client.is_none() {
            // Nothing can be typed into a session we cannot reach: any key
            // asks to try again.
            self.reconnect(window, cx);
            cx.stop_propagation();
            return;
        }
        // A menu is for the mouse: any key closes it, and is for nothing
        // else.
        if self.menu.take().is_some() {
            self.show_selection(window, cx);
            cx.stop_propagation();
            return;
        }
        // Escape folds the list of all that waits.
        if self.questions.overview && event.keystroke.key == "escape" {
            self.fold_overview(window, cx);
            cx.stop_propagation();
            return;
        }
        // What the window said or asked is answered by the next key: Enter
        // for what was asked to be done, any key for the rest to go away. One
        // that came by itself while something else was typed leaves the keys
        // to that.
        if self.said.is_some() && !self.leaves_the_keys() {
            let held = event.keystroke.modifiers;
            // The arrows are for the boxes, where there are several.
            let way = match event.keystroke.key.as_str() {
                "up" => Some(false),
                "down" => Some(true),
                _ => None,
            };
            let stepped = match (&mut self.said, way) {
                (Some(Said::Together(picks)), Some(down)) => {
                    picks.step(down);
                    true
                }
                (Some(Said::Several(several)), Some(down)) => {
                    several.step(down);
                    true
                }
                _ => false,
            };
            if event.keystroke.key == "tab"
                && !held.control
                && !held.alt
                && matches!(self.said, Some(Said::Several(_)))
            {
                self.start_them_on_the_next(window, cx);
                cx.stop_propagation();
                return;
            }
            if stepped {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if matches!(self.said, Some(Said::Clearing(_)))
                && let key @ ("up" | "down") = event.keystroke.key.as_str()
            {
                self.step_through_boxes(key == "down", cx);
                cx.stop_propagation();
                return;
            }
            // Space is for the box, where there is one to tick.
            if event.keystroke.key == "space" && !held.modified() && self.toggle_box(cx) {
                cx.stop_propagation();
                return;
            }
            let agreed = event.keystroke.key == "enter" && !held.modified();
            // It is not what it was when the user agreed: they agree again
            // with a click, and not with a key that was for before.
            if !agreed || !self.takes_a_click() {
                self.answer(agreed, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.said.is_none() && self.writes_what_is_told(&event.keystroke.key, window, cx) {
            return;
        }
        // While a name is asked for, every key is for its prompt.
        if let Some(prompt) = &mut self.naming {
            let held = event.keystroke.modifiers;
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
            } else if event.keystroke.key == "tab" && !held.control && !held.alt {
                self.name_it_on_the_next(window, cx);
            } else {
                let named = prompt.key(&event.keystroke);
                self.named(named, window, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(prompt) = &mut self.renaming {
            let held = event.keystroke.modifiers;
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            let renamed = prompt.key(&event.keystroke);
            self.renamed(renamed, window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // While a task is asked for, every key is for its prompt.
        if let Some(prompt) = &mut self.prompt {
            let held = event.keystroke.modifiers;
            // The key that pastes in a terminal, and the one that pastes
            // everywhere else.
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match prompt.key(&event.keystroke) {
                Outcome::Open => {}
                Outcome::Cancelled => {
                    self.prompt = None;
                    self.show_selection(window, cx);
                }
                Outcome::Asked(task) => {
                    self.prompt = None;
                    self.start_task(task, window, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let held = event.keystroke.modifiers;
        // The agents are shown in the place of the terminal: Escape puts
        // it back, and no other key is for it meanwhile.
        if self.in_settings && event.keystroke.key == "escape" && !held.modified() {
            self.close_settings(window, cx);
            cx.stop_propagation();
            return;
        }
        // What is written for a decision is written in its box, which the
        // plain keys are for.
        if self.decision_shown() && !held.modified() && self.writes_an_answer(window, cx) {
            return;
        }
        // So is what is wrong with something that was tried.
        if self.project_shown().is_some()
            && !held.modified()
            && self.writes_what_is_wrong(window, cx)
        {
            return;
        }
        // So it does for the page of all projects, which has keys of its
        // own, and for that of a project, and so does the key that
        // closes a tab: none is seen.
        let closes = (event.keystroke.key == "escape" && !held.modified())
            || (event.keystroke.key == "w" && held.control && held.shift);
        if closes && self.decision_shown() {
            self.close_decision(window, cx);
            cx.stop_propagation();
            return;
        }
        if !held.modified()
            && self.decision_shown()
            && self.decision_key(&event.keystroke.key, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if closes && self.home_shown() {
            self.close_home(window, cx);
            cx.stop_propagation();
            return;
        }
        if !held.modified() && self.home_shown() && self.home_key(&event.keystroke.key, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        // What is beside the page of a project has the plain keys while it is
        // written in, and Escape goes back to the page from there.
        if self.project_shown().is_some()
            && self.conversation_key(&event.keystroke.key, held, window, cx)
        {
            return;
        }
        if closes && self.project_shown().is_some() {
            self.close_project(window, cx);
            cx.stop_propagation();
            return;
        }
        // The arrows are for its topics.
        if !held.modified()
            && self.project_shown().is_some()
            && self.topics_key(&event.keystroke.key, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        // A stopped session that is looked at is started by Enter, as by
        // a click on its tab.
        if event.keystroke.key == "enter"
            && !held.modified()
            && !self.is_covered()
            && !self.keys_are_for_side()
            && self.stopped_shown(cx).is_some()
        {
            self.start_shown(window, cx);
            cx.stop_propagation();
            return;
        }
        if !held.control || held.alt || held.platform {
            return;
        }
        // The terminals of a page, by where they are on it: only from a
        // terminal, or from nothing in particular, since a box where
        // something is written selects with these keys; and only when
        // there is one on that side.
        let towards = match event.keystroke.key.as_str() {
            "left" => Some(Zone::Left),
            "right" => Some(Zone::Right),
            "up" => Some(Zone::Above),
            "down" => Some(Zone::Below),
            _ => None,
        };
        if let Some(zone) = towards.filter(|_| held.shift) {
            let terminal_has_keys = !self.is_covered()
                && !self.keys_are_for_side()
                && (window.focused(cx).is_none()
                    || self.focus_handle.is_focused(window)
                    || self
                        .shown_view()
                        .is_some_and(|view| view.focus_handle(cx).is_focused(window)));
            if terminal_has_keys && self.select_towards(zone, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        match (event.keystroke.key.as_str(), held.shift) {
            ("t", true) => {
                let place = self.place.clone();
                self.open_tab(&place, &Runs::Terminal, window, cx);
            }
            // A terminal beside the one that has the keys, on its page.
            ("o", true) => self.open_beside(Zone::Right, window, cx),
            ("e", true) => self.open_beside(Zone::Below, window, cx),
            ("n", true) => self.ask_for_task(None, window, cx),
            ("d", true) => self.toggle_review(window, cx),
            ("q", true) => self.toggle_questions(window, cx),
            ("h", true) => self.toggle_home(window, cx),
            ("f", true) if self.side().is_some() => self.spread_side(window, cx),
            // The side is what has the keys, and not the tab next to it.
            ("w", true) if self.keys_are_for_side() => self.close_side(window, cx),
            ("w", true) => self.close_selected(window, cx),
            ("tab", false) => self.select_neighbour(1, window, cx),
            ("tab", true) => self.select_neighbour(-1, window, cx),
            ("pagedown", true) => self.select_neighbour_place(1, window, cx),
            ("pageup", true) => self.select_neighbour_place(-1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}
