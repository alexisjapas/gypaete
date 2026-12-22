//! End-to-end tests of the window: a real program, in a real pseudo-terminal,
//! receiving key presses through GPUI and drawn by the real renderer into an
//! image instead of onto a screen.
//!
//! They need a graphics adapter (a software one is enough) and at least one
//! installed font, which a build sandbox does not have: they are ignored by
//! default and run with `cargo test -p gypaete-desktop -- --ignored`.
//! Set `GYPAETE_SCREENSHOT_DIR` to keep the rendered images.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, ClipboardItem, HeadlessAppContext, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, WindowHandle, point, px, size,
};
use gpui_renderer_wgpu::CosmicTextSystem;
use gypaete_term::pty::Command;
use gypaete_term::{Palette, Rgb, Snapshot};

use crate::cli::Options;
use crate::terminal_element::{CellSize, measure_cell};
use crate::terminal_view::{PADDING, StartFailure, TerminalView};

const TIMEOUT: Duration = Duration::from_secs(20);

/// Colors go through the GPU and back: allow rounding differences.
const COLOR_TOLERANCE: i32 = 3;

/// A headless window running a shell script in a terminal.
struct Harness {
    cx: HeadlessAppContext,
    window: WindowHandle<TerminalView>,
    start_failure: StartFailure,
}

impl Harness {
    /// Opens the window and starts `script` with `sh`.
    fn start(script: &str) -> Self {
        let text_system = Arc::new(CosmicTextSystem::new("DejaVu Sans Mono"));
        let mut cx = HeadlessAppContext::with_platform(
            text_system,
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        // The program's output comes from another thread: waiting for it is
        // expected, not a deadlock.
        cx.allow_parking();

        let options = Options {
            command: Command::new("sh").args(["-c", script]),
            ..Options::default()
        };
        let start_failure = StartFailure::default();
        let view_start_failure = start_failure.clone();
        let window = cx
            .open_window(size(px(640.), px(160.)), |window, cx| {
                cx.new(|cx| TerminalView::new(&options, view_start_failure, window, cx))
            })
            .expect("window opens");
        Self {
            cx,
            window,
            start_failure,
        }
    }

    /// Draws one frame, as the platform would after a change.
    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .expect("window is open");
    }

    /// Draws frames until the screen satisfies `done`.
    fn wait_until(&mut self, what: &str, done: impl Fn(&Snapshot) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let (reached, text) = self
                .window
                .update(&mut self.cx, |view, _, _| {
                    (done(&view.snapshot), view.snapshot.text())
                })
                .expect("window is open");
            if reached {
                return;
            }
            if let Some(error) = self
                .start_failure
                .lock()
                .expect("no panic holds the lock")
                .as_ref()
            {
                panic!("the program did not start: {error}");
            }
            assert!(
                Instant::now() < deadline,
                "never reached: {what}; screen:\n{text}"
            );
            // A real window is woken by the terminal's events; this loop
            // drives the frames itself and has nothing to wait on.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_cursor(&mut self, col: u16, row: u16) {
        self.wait_until(&format!("cursor at column {col}, row {row}"), |snapshot| {
            snapshot.cursor.map(|cursor| (cursor.col, cursor.row)) == Some((col, row))
        });
    }

    /// Presses keys as the platform reports them, separated by spaces, in
    /// GPUI's notation: `a`, `enter`, `ctrl-c`, `shift-tab`.
    fn press(&mut self, keystrokes: &'static str) {
        for keystroke in keystrokes.split(' ') {
            let keystroke = Keystroke::parse(keystroke).expect("valid keystroke");
            self.cx
                .update_window(self.window.into(), |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .expect("window is open");
        }
    }

    /// Hands the window an event as the platform would.
    fn dispatch(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("window is open");
    }

    /// Window position of the middle of the cell at `(col, row)`.
    fn middle_of(&mut self, col: u16, row: u16) -> Point<Pixels> {
        let layout = self
            .window
            .update(&mut self.cx, |view, _, _| view.layout)
            .expect("window is open")
            .expect("a frame was drawn");
        point(
            layout.origin.x + layout.cell.width * (f32::from(col) + 0.5),
            layout.origin.y + layout.cell.height * (f32::from(row) + 0.5),
        )
    }

    /// Turns the wheel by `lines` over a cell; positive scrolls up.
    fn turn_wheel(&mut self, col: u16, row: u16, lines: f32) {
        let position = self.middle_of(col, row);
        self.dispatch(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0., lines)),
            ..ScrollEvent::default()
        }));
    }

    fn press_button(&mut self, col: u16, row: u16) {
        let position = self.middle_of(col, row);
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }));
    }

    fn release_button(&mut self, col: u16, row: u16) {
        let position = self.middle_of(col, row);
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }));
    }

    /// Moves the pointer to a cell, with the left button held or not.
    fn move_pointer(&mut self, col: u16, row: u16, held: bool) {
        let position = self.middle_of(col, row);
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
    }

    /// Presses and releases the left button on a cell.
    fn click(&mut self, col: u16, row: u16) {
        self.press_button(col, row);
        self.release_button(col, row);
    }

    /// Renders the current frame to an image.
    fn render(&mut self, name: &str) -> Rendering {
        let scale = self
            .cx
            .update_window(self.window.into(), |_, window, _| window.scale_factor())
            .expect("window is open");
        let cell = self
            .window
            .update(&mut self.cx, |view, window, _| {
                measure_cell(&view.font, view.font_size, window)
            })
            .expect("window is open");
        let image = self
            .cx
            .capture_screenshot(self.window.into())
            .expect("the frame renders to an image");
        if let Some(directory) = std::env::var_os("GYPAETE_SCREENSHOT_DIR") {
            let path = std::path::Path::new(&directory).join(format!("{name}.png"));
            image.save(&path).expect("screenshot is saved");
        }
        Rendering { image, cell, scale }
    }
}

/// A rendered terminal window and what is needed to find cells in it.
struct Rendering {
    image: image::RgbaImage,
    cell: CellSize,
    /// Image pixels per window pixel.
    scale: f32,
}

impl Rendering {
    /// Image position of a point given in cells from the grid's origin:
    /// `(1.5, 0.5)` is the center of the second cell of the first row.
    fn at(&self, col: f32, row: f32) -> (u32, u32) {
        let to_image = |window_pixels: Pixels| (window_pixels.as_f32() * self.scale) as u32;
        (
            to_image(PADDING + self.cell.width * col),
            to_image(PADDING + self.cell.height * row),
        )
    }

    /// Whether the center of the cell at `(col, row)` has this color.
    fn cell_is(&self, col: u16, row: u16, expected: Rgb) -> bool {
        let (x, y) = self.at(f32::from(col) + 0.5, f32::from(row) + 0.5);
        close(self.image.get_pixel(x, y).0, expected)
    }

    /// Counts the pixels that are not `background` in the cells `first` to
    /// `last` (inclusive) of `row`: the "ink" drawn there.
    fn ink(&self, row: u16, first: u16, last: u16, background: Rgb) -> usize {
        let (left, top) = self.at(f32::from(first), f32::from(row));
        let (right, bottom) = self.at(f32::from(last) + 1., f32::from(row) + 1.);
        (top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .filter(|&(x, y)| !close(self.image.get_pixel(x, y).0, background))
            .count()
    }
}

fn close(pixel: [u8; 4], expected: Rgb) -> bool {
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= COLOR_TOLERANCE;
    near(pixel[0], expected.r) && near(pixel[1], expected.g) && near(pixel[2], expected.b)
}

/// Runs `script` and renders the window once the cursor has reached
/// `(col, row)`, which the script must end on.
fn render(name: &str, script: &str, (col, row): (u16, u16)) -> Rendering {
    // `read` keeps the program, and so its screen, alive.
    let mut harness = Harness::start(&format!("{script}; read -r _"));
    harness.wait_for_cursor(col, row);
    harness.render(name)
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn draws_what_the_program_prints() {
    // Row 0: text. Row 1: four cells with a red background.
    let rendering = render(
        "draws_what_the_program_prints",
        r"printf 'Gypaete\r\n\033[41m    \033[0m\r\n'",
        (0, 2),
    );
    let palette = Palette::default();

    // An empty cell shows the terminal background.
    assert!(rendering.cell_is(20, 3, palette.background));
    // The red cells are filled, and only they are.
    assert!(rendering.cell_is(1, 1, palette.ansi[1]));
    assert!(rendering.cell_is(3, 1, palette.ansi[1]));
    assert!(rendering.cell_is(4, 1, palette.background));
    // The focused cursor is a filled block where the program left it.
    assert!(rendering.cell_is(0, 2, palette.cursor));

    // The seven letters put ink in their cells and nowhere else on the row.
    assert!(rendering.ink(0, 0, 6, palette.background) > 20);
    assert_eq!(rendering.ink(0, 7, 40, palette.background), 0);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn keeps_text_on_the_grid() {
    // Row 0: styles and colors. Row 1: a wide character (two cells) between
    // markers, then a letter with a combining accent between markers.
    // Rows 2 to 4: a box, whose lines only join if rows and columns are
    // placed exactly.
    let rendering = render(
        "keeps_text_on_the_grid",
        concat!(
            r"printf '\033[1mbold\033[0m \033[3mitalic\033[0m \033[4munder\033[0m ",
            r"\033[9mstrike\033[0m \033[7minverse\033[0m \033[38;2;255;165;0morange\033[0m\r\n'; ",
            r"printf 'a日b  ce\314\201d\r\n'; ",
            r"printf '┌────┐\r\n│ ok │\r\n└────┘\r\n'",
        ),
        (0, 5),
    );
    let background = Palette::default().background;

    // "a日b": the wide character takes columns 1 and 2, so `b` is in column 3
    // and columns 4 and 5 stay empty.
    assert!(rendering.ink(1, 0, 0, background) > 0, "`a` is missing");
    assert!(
        rendering.ink(1, 3, 3, background) > 0,
        "`b` is not in column 3"
    );
    assert_eq!(
        rendering.ink(1, 4, 5, background),
        0,
        "`b` was pushed right"
    );

    // "ce◌́d": the accent combines with `e` instead of taking a cell, so `d`
    // is in column 8 and column 9 stays empty.
    assert!(
        rendering.ink(1, 8, 8, background) > 0,
        "`d` is not in column 8"
    );
    assert_eq!(
        rendering.ink(1, 9, 12, background),
        0,
        "`d` was pushed right"
    );

    // Inverse video paints the cell background with the foreground color.
    let inverse_starts_at = "bold italic under strike ".len() as u16;
    assert!(!rendering.cell_is(inverse_starts_at - 1, 0, Palette::default().foreground));
    assert!(rendering.ink(0, inverse_starts_at, inverse_starts_at + 6, background) > 500);

    // The box is six cells wide and three rows tall, with nothing beside it.
    for row in 2..=4 {
        assert!(rendering.ink(row, 0, 5, background) > 0);
        assert_eq!(rendering.ink(row, 6, 40, background), 0);
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn key_presses_reach_the_program() {
    // The program reads one line and shows what it received between brackets.
    let mut harness =
        Harness::start(r#"printf '> '; read -r line; printf '[%s]\r\n' "$line"; read -r _"#);
    harness.wait_for_cursor(2, 0);

    // Letters arrive as text input, the other keys as key presses. The
    // mistyped `x` is erased, and the space must be sent exactly once.
    harness.press("h x backspace i space shift-y o u enter");

    harness.wait_until("the program echoes the line", |snapshot| {
        snapshot.row_text(1) == "[hi You]"
    });
    let text = harness
        .window
        .update(&mut harness.cx, |view, _, _| view.snapshot.row_text(0))
        .expect("window is open");
    // What the terminal echoed while the line was typed.
    assert_eq!(text, "> hi You");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn control_keys_reach_the_program() {
    // Ctrl+C interrupts everything running in the terminal: `cat`, which
    // ends, and the shell, which says so instead of ending because it traps
    // the signal.
    let mut harness = Harness::start(r#"trap 'printf "interrupted\r\n"' INT; cat; read -r _"#);
    // Nothing shows that `cat` is ready: a key typed too early is echoed by
    // the terminal all the same, so wait for that echo.
    harness.press("a");
    harness.wait_for_cursor(1, 0);

    harness.press("ctrl-c");

    harness.wait_until("the shell reports the interruption", |snapshot| {
        snapshot.text().contains("interrupted")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn shift_page_keys_scroll_the_history() {
    // Many more lines than the window has rows.
    let mut harness = Harness::start(concat!(
        r"i=1; while [ $i -le 60 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"read -r _",
    ));
    harness.wait_until("the last line is printed", |snapshot| {
        snapshot.text().contains("line 60")
    });

    harness.press("shift-pageup");
    harness.wait_until("the view shows older lines", |snapshot| {
        snapshot.display_offset > 0 && !snapshot.text().contains("line 60")
    });

    harness.press("shift-pagedown");
    harness.wait_until("the view is back on the last lines", |snapshot| {
        snapshot.display_offset == 0 && snapshot.text().contains("line 60")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn paste_reaches_the_program() {
    let mut harness =
        Harness::start(r#"printf '> '; read -r line; printf '[%s]\r\n' "$line"; read -r _"#);
    harness.wait_for_cursor(2, 0);
    harness.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("from the clipboard".to_owned()));
    });

    harness.press("ctrl-shift-v enter");

    harness.wait_until("the program echoes the pasted line", |snapshot| {
        snapshot.row_text(1) == "[from the clipboard]"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_program_can_copy_to_the_clipboard() {
    // OSC 52 carries the text in base64: this is "gypaete".
    let mut harness = Harness::start(r"printf '\033]52;c;Z3lwYWV0ZQ==\007done\r\n'; read -r _");
    harness.wait_until("the program is done", |snapshot| {
        snapshot.text().contains("done")
    });

    // The copy travels as an event, separately from the screen.
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        let copied = harness
            .cx
            .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        if copied.as_deref() == Some("gypaete") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the clipboard holds {copied:?} instead of the copied text"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_wheel_scrolls_the_history_when_no_program_asks_for_it() {
    let mut harness = Harness::start(concat!(
        r"i=1; while [ $i -le 60 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"read -r _",
    ));
    harness.wait_until("the last line is printed", |snapshot| {
        snapshot.text().contains("line 60")
    });

    harness.turn_wheel(0, 0, 3.);
    harness.wait_until("the view went three lines back", |snapshot| {
        snapshot.display_offset == 3
    });

    harness.turn_wheel(0, 0, -3.);
    harness.wait_until("the view is back on the last lines", |snapshot| {
        snapshot.display_offset == 0
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_mouse_is_reported_to_a_program_that_asks_for_it() {
    // The program asks for mouse events in the SGR encoding, on the alternate
    // screen like a full-screen agent interface. It reads nothing: what the
    // terminal sends it is echoed on the screen by the pseudo-terminal, with
    // the escape character shown as `^[`.
    let mut harness =
        Harness::start(r"printf '\033[?1049h\033[?1000h\033[?1006hready\r\n'; read -r _");
    harness.wait_for_cursor(0, 1);

    // One notch up over the third column of the second row.
    harness.turn_wheel(2, 1, 1.);
    harness.wait_until(
        "the wheel is reported, and not as cursor keys",
        |snapshot| snapshot.row_text(1) == "^[[<64;3;2M",
    );

    // A click on the fifth column of the first row: a press, then a release.
    harness.click(4, 0);
    harness.wait_until("the click is reported", |snapshot| {
        snapshot.row_text(1) == "^[[<64;3;2M^[[<0;5;1M^[[<0;5;1m"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_drag_is_reported_cell_by_cell() {
    // Mode 1002: presses, releases, and movement while a button is held.
    let mut harness = Harness::start(r"printf '\033[?1002h\033[?1006hready\r\n'; read -r _");
    harness.wait_for_cursor(0, 1);

    // Moving without a button is not something this mode reports.
    harness.move_pointer(1, 0, false);
    harness.press_button(4, 0);
    // Twice on the same cell: reported once.
    harness.move_pointer(6, 0, true);
    harness.move_pointer(6, 0, true);
    harness.release_button(6, 0);

    harness.wait_until("press, one movement, release", |snapshot| {
        snapshot.row_text(1) == "^[[<0;5;1M^[[<32;7;1M^[[<0;7;1m"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_wheel_sends_cursor_keys_to_a_full_screen_program_without_mouse() {
    let mut harness = Harness::start(r"printf '\033[?1049hready\r\n'; read -r _");
    harness.wait_for_cursor(0, 1);

    harness.turn_wheel(0, 0, 2.);
    harness.wait_until("two up arrows reach the program", |snapshot| {
        snapshot.row_text(1) == "^[[A^[[A"
    });

    // A click is not something this program asked to hear about.
    harness.click(4, 0);
    harness.press("x");
    harness.wait_until("only the key arrives", |snapshot| {
        snapshot.row_text(1) == "^[[A^[[Ax"
    });
}
