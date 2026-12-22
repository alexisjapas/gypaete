//! The terminal view: owns a terminal and turns window input into bytes.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, EntityInputHandler, FocusHandle, Focusable, Font,
    KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollEvent, SharedString, Task, UTF16Selection, Window, div, font, prelude::*, px,
};
use gypaete_term::input::{self, Key, Modifiers, MouseAction, Wheel};
use gypaete_term::pty::Command;
use gypaete_term::{
    GridSize, Modes, Palette, Snapshot, Terminal, TerminalConfig, TerminalError, TerminalEvent,
};

use crate::cli::Options;
use crate::metrics::Metrics;
use crate::terminal_element::{GridLayout, TerminalElement};

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// Monospace fonts tried in order when `GYPAETE_FONT` is not set. A bundled
/// font will replace this guesswork once there is a settings file.
const FONT_CANDIDATES: &[&str] = &[
    "JetBrains Mono",
    "Fira Code",
    "Fira Mono",
    "Iosevka",
    "Cascadia Code",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Menlo",
    "Consolas",
];

const FONT_SIZE: Pixels = px(14.);
/// Space between the window edge and the grid.
pub(crate) const PADDING: Pixels = px(6.);

/// Delay between two characters typed by `--bench-typing`: long enough for
/// each one to get its own frame, even on a 30 Hz display.
const BENCH_KEYSTROKE_INTERVAL: Duration = Duration::from_millis(40);
/// Time left to the window and the program to settle before and after.
const BENCH_SETTLE: Duration = Duration::from_millis(500);
/// A new line is typed after this many characters, so the screen scrolls.
const BENCH_LINE_LENGTH: u32 = 60;

/// Where the view leaves the reason the program could not be started, for
/// whoever runs the event loop to report once the application has quit.
pub(crate) type StartFailure = Arc<Mutex<Option<TerminalError>>>;

/// A running terminal and the tasks that serve it.
struct Session {
    terminal: Terminal,
    _event_task: Task<()>,
    _bench_task: Option<Task<()>>,
}

pub(crate) struct TerminalView {
    /// `None` until the first layout. The program is started when the size
    /// of the grid is known: started any earlier, it would draw its first
    /// screen for a size that is only a guess.
    session: Option<Session>,
    /// The program to start, taken at the first layout.
    command: Option<Command>,
    bench_typing: Option<u32>,
    start_failure: StartFailure,
    /// Reused from frame to frame: refilled in place by the terminal.
    pub(crate) snapshot: Snapshot,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) font: Font,
    pub(crate) font_size: Pixels,
    /// Where the cursor was last drawn, for input-method popups.
    pub(crate) cursor_bounds: Option<Bounds<Pixels>>,
    /// Where the grid was drawn in the last frame; `None` before the first.
    pub(crate) layout: Option<GridLayout>,
    /// The cell the pointer was last seen on: programs are told about
    /// movement from cell to cell, not from pixel to pixel.
    pointer_cell: Option<(u16, u16)>,
    pub(crate) metrics: Metrics,
    print_metrics: bool,
    /// Wheel movement not yet turned into whole lines.
    scroll_remainder: Pixels,
}

impl TerminalView {
    pub(crate) fn new(
        options: &Options,
        start_failure: StartFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            session: None,
            command: Some(options.command.clone()),
            bench_typing: options.bench_typing,
            start_failure,
            snapshot: Snapshot {
                // Until the first frame, so the window does not flash black.
                background: Palette::default().background,
                ..Snapshot::default()
            },
            focus_handle,
            font: pick_font(cx),
            font_size: FONT_SIZE,
            cursor_bounds: None,
            layout: None,
            pointer_cell: None,
            metrics: Metrics::new(Instant::now()),
            print_metrics: options.metrics,
            scroll_remainder: px(0.),
        }
    }

    /// Gives the terminal the size of the grid that fits in the view, and
    /// starts the program the first time that size is known.
    pub(crate) fn layout(
        &mut self,
        grid: GridSize,
        cell_pixels: (u16, u16),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = &self.session {
            session.terminal.resize(grid, cell_pixels);
        } else if let Some(command) = self.command.take() {
            self.start(command, grid, cell_pixels, window, cx);
        }
    }

    /// Refills the view's snapshot with the current screen and lends it to
    /// the caller, who gives it back by assigning `snapshot`: its allocations
    /// are reused from frame to frame.
    pub(crate) fn take_snapshot(&mut self) -> Snapshot {
        let mut snapshot = std::mem::take(&mut self.snapshot);
        if let Some(session) = &self.session {
            session.terminal.snapshot(&mut snapshot);
        }
        snapshot
    }

    fn start(
        &mut self,
        command: Command,
        size: GridSize,
        cell_pixels: (u16, u16),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The terminal produces its events on background threads; the view
        // consumes them on the UI thread.
        let (sender, events) = async_channel::unbounded();
        // Output can arrive in thousands of chunks per second while a frame
        // is drawn at most once per display refresh: one pending wake-up is
        // enough.
        let wake_pending = Arc::new(AtomicBool::new(false));

        let config = TerminalConfig {
            command,
            size,
            cell_pixels,
            ..TerminalConfig::default()
        };
        let spawned = Terminal::spawn(config, {
            let wake_pending = Arc::clone(&wake_pending);
            move |event| {
                if event == TerminalEvent::Wakeup && wake_pending.swap(true, Ordering::AcqRel) {
                    return;
                }
                // Fails only when the view is gone, at shutdown.
                let _ = sender.try_send(event);
            }
        });
        let terminal = match spawned {
            Ok(terminal) => terminal,
            Err(error) => {
                if let Ok(mut failure) = self.start_failure.lock() {
                    *failure = Some(error);
                }
                cx.quit();
                return;
            }
        };

        let event_task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if event == TerminalEvent::Wakeup {
                    // Cleared before redrawing: output arriving from now on
                    // must schedule another frame.
                    wake_pending.store(false, Ordering::Release);
                }
                let alive = this.update_in(cx, |this, window, cx| {
                    this.handle_event(event, window, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let bench_task = self.bench_typing.map(|keystrokes| {
            cx.spawn_in(window, async move |this, cx| {
                let executor = cx.background_executor().clone();
                let timer = |duration| executor.timer(duration);
                timer(BENCH_SETTLE).await;
                for index in 0..keystrokes {
                    let byte = if (index + 1) % BENCH_LINE_LENGTH == 0 {
                        b'\r'
                    } else {
                        b'a' + (index % 26) as u8
                    };
                    if this
                        .update(cx, |this, _| this.send_input(vec![byte]))
                        .is_err()
                    {
                        return;
                    }
                    timer(BENCH_KEYSTROKE_INTERVAL).await;
                }
                timer(BENCH_SETTLE).await;
                let _ = this.update(cx, |this, cx| this.quit(cx));
            })
        });

        self.session = Some(Session {
            terminal,
            _event_task: event_task,
            _bench_task: bench_task,
        });
    }

    fn terminal(&self) -> Option<&Terminal> {
        self.session.as_ref().map(|session| &session.terminal)
    }

    fn handle_event(&mut self, event: TerminalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TerminalEvent::Wakeup => {
                self.metrics.output_received();
                cx.notify();
            }
            TerminalEvent::Title(title) => {
                window.set_window_title(title.as_deref().unwrap_or(WINDOW_TITLE));
            }
            TerminalEvent::Bell => {}
            TerminalEvent::ClipboardStore(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            // The window is the program: it closes with it.
            TerminalEvent::Exited { .. } => self.quit(cx),
        }
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        if self.print_metrics {
            eprint!("{}", self.metrics.report(Instant::now()));
            // The application can be asked to quit more than once.
            self.print_metrics = false;
        }
        cx.quit();
    }

    fn send_input(&mut self, bytes: Vec<u8>) {
        let Some(session) = &self.session else {
            return;
        };
        self.metrics.input_sent(Instant::now());
        session.terminal.send_input(bytes);
    }

    fn paste(&mut self, text: &str) {
        if let Some(modes) = self.terminal().map(Terminal::modes) {
            self.send_input(input::encode_paste(text, modes));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let held = keystroke.modifiers;

        // The platform key (Super, Command) belongs to the desktop.
        if held.platform {
            return;
        }

        if held.control && held.shift && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste(&text);
            }
            cx.stop_propagation();
            return;
        }

        let Some(terminal) = self.terminal() else {
            return;
        };
        let modes = terminal.modes();
        if held.shift && !modes.contains(Modes::ALT_SCREEN) {
            let page = i32::from(terminal.size().rows.saturating_sub(1).max(1));
            let lines = match keystroke.key.as_str() {
                "pageup" => Some(page),
                "pagedown" => Some(-page),
                _ => None,
            };
            if let Some(lines) = lines {
                terminal.scroll(lines);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        let modifiers = translate_modifiers(held);
        let Some(key) = translate_key(keystroke, event.prefer_character_input) else {
            // Plain text: left to the input handler below, which also
            // receives what dead keys and input methods compose.
            return;
        };
        if let Some(bytes) = input::encode_key(key, modifiers, modes) {
            self.send_input(bytes);
        }
        // A key we recognize must not also be inserted as text.
        cx.stop_propagation();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // No frame yet means nothing to scroll.
        let (Some(layout), Some(modes)) = (self.layout, self.terminal().map(Terminal::modes))
        else {
            return;
        };
        let line_height = layout.cell.height;
        self.scroll_remainder += event.delta.pixel_delta(line_height).y;
        let lines = (self.scroll_remainder / line_height).trunc();
        if lines == 0. {
            return;
        }
        self.scroll_remainder -= line_height * lines;

        let (col, row) = layout.cell_at(event.position);
        let modifiers = translate_modifiers(event.modifiers);
        match input::wheel(lines as i32, col, row, modifiers, modes) {
            Wheel::Input(bytes) => self.send_report(bytes),
            Wheel::History(lines) => {
                if let Some(terminal) = self.terminal() {
                    terminal.scroll(lines);
                    cx.notify();
                }
            }
            Wheel::Ignored => {}
        }
    }

    /// Sends the program something it asked to be told about. Not counted
    /// as input for the latency statistics: nothing says the program will
    /// react to it.
    fn send_report(&mut self, bytes: Vec<u8>) {
        if let Some(terminal) = self.terminal() {
            terminal.send_report(bytes);
        }
    }

    /// Tells the program about a mouse event, if it asked for such events.
    fn report_mouse(
        &mut self,
        action: MouseAction,
        position: Point<Pixels>,
        held: gpui::Modifiers,
    ) {
        let (Some(layout), Some(modes)) = (self.layout, self.terminal().map(Terminal::modes))
        else {
            return;
        };
        let (col, row) = layout.cell_at(position);
        if let Some(bytes) = input::encode_mouse(action, col, row, translate_modifiers(held), modes)
        {
            self.send_report(bytes);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if let Some(button) = translate_button(event.button) {
            self.report_mouse(MouseAction::Press(button), event.position, event.modifiers);
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(button) = translate_button(event.button) {
            self.report_mouse(
                MouseAction::Release(button),
                event.position,
                event.modifiers,
            );
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(layout) = self.layout else {
            return;
        };
        let cell = layout.cell_at(event.position);
        if self.pointer_cell.replace(cell) == Some(cell) {
            return;
        }
        let button = event.pressed_button.and_then(translate_button);
        self.report_mouse(MouseAction::Move(button), event.position, event.modifiers);
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .p(PADDING)
            .bg(crate::terminal_element::to_hsla(self.snapshot.background))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_any_mouse_down(cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move));
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            root = root
                .on_mouse_up(button, cx.listener(Self::on_mouse_up))
                // A button pressed on the terminal and released elsewhere is
                // released all the same: the program must hear about it.
                .on_mouse_up_out(button, cx.listener(Self::on_mouse_up));
        }
        root.child(TerminalElement::new(cx.entity()))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Text input from the platform: typed characters, composed characters (dead
/// keys) and what an input method commits. A terminal has no editable text of
/// its own, so everything about ranges and marked text is declined: text in
/// the middle of composition is not shown yet, only its result is sent.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // An empty selection, rather than none, is what tells the platform
        // that text can be typed here.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.send_input(text.as_bytes().to_vec());
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, _: &mut Context<Self>) {
        if let Some(text) = item.text() {
            TerminalView::paste(self, &text);
        }
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn translate_modifiers(held: gpui::Modifiers) -> Modifiers {
    Modifiers {
        shift: held.shift,
        alt: held.alt,
        control: held.control,
    }
}

/// Maps a button to one a terminal can report; the navigation buttons of a
/// mouse have no terminal equivalent.
fn translate_button(button: MouseButton) -> Option<input::MouseButton> {
    match button {
        MouseButton::Left => Some(input::MouseButton::Left),
        MouseButton::Middle => Some(input::MouseButton::Middle),
        MouseButton::Right => Some(input::MouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

/// Maps a keystroke to a terminal key, or `None` when it is plain text.
fn translate_key(keystroke: &Keystroke, prefer_character_input: bool) -> Option<Key> {
    let held = keystroke.modifiers;
    let key = match keystroke.key.as_str() {
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        name => {
            if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return Some(Key::Function(number));
            }
            // Characters matter as keys only with Control or Alt, and not
            // when the platform says the modifiers are part of typing a
            // character (AltGr on Windows).
            if !(held.control || held.alt) || prefer_character_input {
                return None;
            }
            if name == "space" {
                return Some(Key::Char(' '));
            }
            let mut characters = name.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => Key::Char(character),
                _ => return None,
            }
        }
    };
    Some(key)
}

/// Picks the terminal font: `GYPAETE_FONT` if set, else the first installed
/// candidate, else the platform's generic monospace font.
fn pick_font(cx: &App) -> Font {
    if let Some(family) = std::env::var("GYPAETE_FONT")
        .ok()
        .filter(|family| !family.is_empty())
    {
        return font(SharedString::from(family));
    }
    let installed = cx.text_system().all_font_names();
    let family = FONT_CANDIDATES
        .iter()
        .find(|candidate| installed.iter().any(|name| name == *candidate))
        .copied()
        .unwrap_or("monospace");
    font(family)
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers as Held;

    use super::*;

    fn keystroke(key: &str, modifiers: Held) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn named_keys_are_keys_whatever_the_modifiers() {
        assert_eq!(
            translate_key(&keystroke("enter", Held::default()), false),
            Some(Key::Enter)
        );
        assert_eq!(
            translate_key(&keystroke("pageup", Held::default()), false),
            Some(Key::PageUp)
        );
        assert_eq!(
            translate_key(&keystroke("f5", Held::default()), false),
            Some(Key::Function(5))
        );
    }

    #[test]
    fn characters_are_keys_only_with_control_or_alt() {
        let control = Held {
            control: true,
            ..Held::default()
        };
        let alt = Held {
            alt: true,
            ..Held::default()
        };

        assert_eq!(translate_key(&keystroke("c", Held::default()), false), None);
        // The letter F is text, not a function key.
        assert_eq!(translate_key(&keystroke("f", Held::default()), false), None);
        assert_eq!(
            translate_key(&keystroke("c", control), false),
            Some(Key::Char('c'))
        );
        assert_eq!(
            translate_key(&keystroke("space", control), false),
            Some(Key::Char(' '))
        );
        assert_eq!(
            translate_key(&keystroke("b", alt), false),
            Some(Key::Char('b'))
        );
        assert_eq!(
            translate_key(&keystroke("q", alt), true),
            None,
            "the platform asked for character input"
        );
    }
}
