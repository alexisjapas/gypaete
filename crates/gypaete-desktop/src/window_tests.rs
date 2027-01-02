//! End-to-end tests of the window: a daemon in the test process, real
//! programs in real pseudo-terminals, key presses going through GPUI, and
//! the real renderer drawing into an image instead of onto a screen.
//!
//! They need a graphics adapter (a software one is enough) and at least one
//! installed font. `cargo test` skips them unless it is given `-- --ignored`.
//! `nix flake check` runs them in its build sandbox, on lavapipe and the
//! fonts the flake gives.
//! Set `GYPAETE_SCREENSHOT_DIR` to keep the rendered images.

mod computers;
mod decisions;
mod elsewhere;
mod folds;
mod home;
mod project;
mod pulls;
mod questions;
mod review;
mod reviewer;
mod setup;
mod sizes;
mod talk;
mod together;
mod topics;
mod updates;
mod voice;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, HeadlessAppContext, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput,
    Point, ScrollDelta, ScrollEvent, Window, WindowHandle, point, px, size,
};
use gpui_renderer_wgpu::CosmicTextSystem;
use gypaete_client::{
    AgentEvent, AgentEventKind, Client, Comparison, CreateSession, Exit, HandoverStep, InWorktree,
    Proposal, QuestionChange, RuntimeDir, SessionId, Status, Subject, WindowLink, WindowRequest,
    WindowSocket, WindowWord, window_sockets,
};
use gypaete_daemon::{
    Daemon, DaemonConfig, GhCli, GitCli, HostLauncher, Launch, LeakTools, ThreadLauncher,
};
use gypaete_term::{Modes, Palette, Rgb, Snapshot};

use crate::Failure;
use crate::cli::Options;
use crate::left;
use crate::menu::{self, Action, Runs};
use crate::metrics::Metrics;
use crate::places::{self, Line, Place, Row};
use crate::settings::{self, Frame};
use crate::terminal_element::{CellSize, measure_cell};
use crate::terminal_view::TerminalView;
use crate::theme::{self, Theme};
use crate::workspace::{
    Compared, Connector, DaemonBuild, End, NoFrame, Reopen, Said, Workspace, session_to_create,
};
use crate::zoom;

mod gallery;
mod mains;
mod readme;
mod remains;

/// The line of what is in no repository, in the list.
const TERMINALS: &str = "place:/";

/// Somewhere in the list where there is no line.
const NOTHING: Point<Pixels> = point(px(40.), px(120.));

const TIMEOUT: Duration = Duration::from_secs(20);

/// Colors go through the GPU and back: allow rounding differences.
const COLOR_TOLERANCE: i32 = 3;

/// A headless window on the sessions of a daemon that runs in the test
/// process, with the hosts of its sessions on threads.
struct Harness {
    cx: HeadlessAppContext,
    window: WindowHandle<Workspace>,
    connector: Connector,
    daemon: Option<Daemon>,
}

/// The name of the directory of a harness. Short on purpose: the path of a
/// socket is limited to about a hundred bytes.
///
/// Where pictures are kept to be compared (ADR 0059), what they show must
/// be the same from one run to the next: the name is made of the test and
/// of how many harnesses it opened before, not of the process.
fn harness_directory() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    thread_local! {
        static OPENED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    if std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_none() {
        return format!(
            "gyp-w-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
    }
    let test = std::thread::current().name().unwrap_or("").to_owned();
    let opened = OPENED.with(|opened| opened.replace(opened.get() + 1));
    // The same name gives the same hash in every run: FNV-1a.
    let hash = test.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("gyp-t-{hash:08x}-{opened}")
}
impl Harness {
    /// Opens the window on a new session running `script` with `sh`.
    fn start(script: &str) -> Self {
        Self::with_program(&["sh", "-c", script])
    }

    /// Opens the window on a new session running `program`.
    fn with_program(program: &[&str]) -> Self {
        let directory = std::env::temp_dir().join(harness_directory());
        // What a run that was killed left there.
        let _ = std::fs::remove_dir_all(&directory);
        let connector = Connector {
            // No agent of the machine the tests run on is found, and none
            // is started: only those a test puts there.
            agents_path: Some(directory.join("agents").to_string_lossy().into_owned()),
            voice_program: directory.join("agents/gypaete-voice"),
            runtime_dir: RuntimeDir::new(directory),
            // The daemon of a test is started by the test.
            daemon_program: None,
            starts_daemon: false,
            reopen: None,
        };
        let daemon = start_daemon(&connector);
        // What a window starts, it starts where it was started: not in this
        // repository, whose environment would be loaded.
        std::env::set_current_dir(std::env::temp_dir()).expect("go to the temporary directory");

        let text_system = Arc::new(CosmicTextSystem::new("DejaVu Sans Mono"));
        let mut cx = HeadlessAppContext::with_platform(
            text_system,
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        // What sessions report comes from other threads: waiting for it is
        // expected, not a deadlock.
        cx.allow_parking();

        let options = Options {
            program: program.iter().map(|word| (*word).to_owned()).collect(),
            ..Options::default()
        };
        let window = open_window(&mut cx, &connector, &options);
        Self {
            cx,
            window,
            connector,
            daemon: Some(daemon),
        }
    }

    /// Gives the window another size, as dragging its edge would.
    fn resize(&mut self, width: f32, height: f32) {
        let scale = self
            .cx
            .update_window(self.window.into(), |_, window, _| {
                window.resize(size(px(width), px(height)));
                window.scale_factor()
            })
            .expect("window is open");
        // A headless platform does not tell the window of its new size by
        // itself, and does along with its scale.
        self.cx
            .simulate_window_scale_factor_change(self.window.into(), scale);
        self.draw();
        self.draw();
    }

    /// Closes the window, as its user would, and opens another one: with no
    /// program to start, on whatever sessions the daemon has.
    fn reopen_window(&mut self) {
        self.reopen_window_with(&Options::default());
    }

    /// Closes the window and opens another one, with these options.
    fn reopen_window_with(&mut self, options: &Options) {
        self.cx
            .update_window(self.window.into(), |_, window, _| window.remove_window())
            .expect("window is open");
        self.cx.run_until_parked();
        self.window = open_window(&mut self.cx, &self.connector, options);
    }

    /// Stops the daemon. The sessions and their hosts go on.
    fn stop_daemon(&mut self) {
        self.daemon = None;
    }

    /// Stops every session and the daemon, as the icon of the notification
    /// area does when it is asked to stop everything. The window hears of
    /// it, and is left as it is for the test to look at.
    fn stop_everything(&mut self) {
        let socket = self.connector.runtime_dir.daemon_socket();
        let other = gypaete_client::Client::connect(&socket, "test icon", |_| {})
            .expect("connect to the daemon");
        let asking = std::thread::spawn(move || other.quit());
        self.wait_for_window("the window is on its way out", |window| window.quitting);
        asking
            .join()
            .expect("the other client ended")
            .expect("everything stopped");
        self.stop_daemon();
    }

    /// Gives the daemons started from here on a `gypaete` program that
    /// runs a program again without asking: what `gypaete run-again` does
    /// once the user has pressed Enter.
    fn run_programs_again_without_asking(&mut self) {
        let program = self.connector.runtime_dir.path().join("gypaete");
        write_program(&program, "#!/bin/sh\nshift 2\nexec \"$@\"\n");
        self.connector.daemon_program = Some(program);
    }

    fn start_daemon(&mut self) {
        self.daemon = Some(start_daemon(&self.connector));
    }

    /// Reports an event of the agent of a session, as one of its hooks
    /// would.
    fn report(&mut self, session: &SessionId, event: AgentEvent) {
        let socket = self.connector.runtime_dir.daemon_socket();
        gypaete_client::report(&socket, "test hook", session, event, TIMEOUT)
            .expect("the daemon takes the report in");
    }

    /// Starts `script` in one more session, which the window then shows.
    fn start_session(&mut self, script: &str) {
        let create = session_to_create(&["sh".to_owned(), "-c".to_owned(), script.to_owned()]);
        self.window
            .update(&mut self.cx, |workspace, window, cx| {
                workspace.start(create, None, window, cx);
            })
            .expect("window is open");
    }

    /// Where a part of the window is drawn, by the name the window gives
    /// it: its middle.
    fn middle_of_part(&mut self, name: &str) -> Point<Pixels> {
        self.draw();
        let drawn = self
            .window
            .update(&mut self.cx, |window, _, _| window.drawn.at(name))
            .expect("window is open");
        drawn
            .unwrap_or_else(|| panic!("{name} is not drawn"))
            .center()
    }

    /// Clicks on a part of the window.
    fn click_on(&mut self, name: &str) {
        let position = self.middle_of_part(name);
        self.click_at(position);
    }

    /// Clicks twice in a row on a part of the window.
    fn click_twice_on(&mut self, name: &str) {
        let position = self.middle_of_part(name);
        for click_count in [1, 2] {
            self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            }));
            self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count,
            }));
            self.draw();
        }
    }

    /// Where a part of the window is drawn.
    fn part(&mut self, name: &str) -> Bounds<Pixels> {
        self.draw();
        let drawn = self
            .window
            .update(&mut self.cx, |window, _, _| window.drawn.at(name))
            .expect("window is open");
        drawn.unwrap_or_else(|| panic!("{name} is not drawn"))
    }

    /// Moves the pointer with the left button held.
    fn drag_to(&mut self, position: Point<Pixels>) {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
        self.draw();
    }

    /// Drags what is at `from` over `to`, and holds it there.
    fn hold(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.press_button_at(from);
        self.draw();
        // It is dragged from the first pixels on, and what it can be
        // dropped on is there from then on.
        self.drag_to(from + point(px(4.), px(4.)));
        self.drag_to(to);
    }

    /// Drags a tab onto a part of the window, at a place given from 0 to 1
    /// from its top left corner.
    fn drag_tab(&mut self, tab: &SessionId, onto: &str, (x, y): (f32, f32)) {
        let from = self.middle_of_part(&format!("tab:{tab}"));
        let onto = self.part(onto);
        let to = onto.origin + point(onto.size.width * x, onto.size.height * y);
        self.hold(from, to);
        self.release_button_at(to);
        self.draw();
    }

    /// Agrees to the name that is proposed for a new worktree.
    fn agree_to_the_name(&mut self) -> String {
        self.wait_for_window("a name is proposed", |window| {
            window
                .naming
                .as_ref()
                .is_some_and(|prompt| prompt.is_untouched())
        });
        let name = self
            .window
            .update(&mut self.cx, |window, _, _| {
                let prompt = window.naming.as_ref().expect("the name is asked");
                prompt.text().to_owned()
            })
            .expect("window is open");
        self.press("enter");
        name
    }

    /// Presses the right button on a part of the window, and returns
    /// where: its menu opens there.
    fn right_click_on(&mut self, name: &str) -> Point<Pixels> {
        let position = self.middle_of_part(name);
        self.right_click_at(position);
        position
    }

    /// The name the window gives the tab of the session at `index` among
    /// its sessions.
    fn tab(&mut self, index: usize) -> String {
        self.window
            .update(&mut self.cx, |window, _, _| {
                format!("tab:{}", window.sessions[index].id)
            })
            .expect("window is open")
    }

    /// Puts a program that stands for an agent where the window looks for
    /// agents, and has the window look again. It prints how it was
    /// started, then reads.
    fn install_agent(&mut self, name: &str) {
        self.install_program(name, r#"printf 'agent %s in %s\r\n' "${0##*/}" "$PWD""#);
        self.act(|window, w, cx| window.list_agents(w, cx));
        let name = name.to_owned();
        self.wait_for_window("the agent is found", move |window| {
            window
                .agents
                .iter()
                .any(|agent| agent.name == name && agent.installed)
        });
    }

    /// Puts a program where agents are looked for: it does `what`, then reads.
    fn install_program(&self, name: &str, what: &str) {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = self.connector.runtime_dir.path().join("agents");
        std::fs::create_dir_all(&directory).expect("create a directory");
        let program = directory.join(name);
        let script = format!("#!/bin/sh\n{what}\nexec cat\n");
        std::fs::write(&program, script).expect("write the program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("make it a program");
    }

    /// The lines of the list of the window.
    fn rows(&mut self) -> Vec<Row> {
        self.window
            .update(&mut self.cx, |window, _, _| window.rows())
            .expect("window is open")
    }

    /// Does to the window what one of its buttons does.
    fn act(&mut self, action: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)) {
        self.window
            .update(&mut self.cx, action)
            .expect("window is open");
    }

    /// What the window says of itself.
    fn act_for<R>(&mut self, look: impl FnOnce(&Workspace) -> R) -> R {
        self.cx
            .update_window(self.window.into(), |root, _, cx| {
                let window = root.downcast::<Workspace>().expect("the window is one");
                look(window.read(cx))
            })
            .expect("window is open")
    }

    /// Answers as a desktop that draws nothing around the window.
    fn leave_the_frame_to_the_window(&mut self) {
        self.cx.update(|cx| {
            cx.set_global(NoFrame);
            cx.refresh_windows();
        });
    }

    /// The terminal view the window shows.
    fn view(&mut self) -> Entity<TerminalView> {
        self.window
            .update(&mut self.cx, |workspace, _, _| {
                workspace.shown_view().cloned()
            })
            .expect("window is open")
            .expect("the window shows a session")
    }

    /// The screen of the session shown, as of the last frame drawn.
    fn screen(&mut self) -> Snapshot {
        let view = self.view();
        self.cx.update(|cx| view.read(cx).snapshot.clone())
    }

    /// Draws one frame, as the platform would after a change.
    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.draw_meanwhile();
    }

    /// Draws a frame, and leaves what is done away from the UI thread where
    /// it is.
    fn draw_meanwhile(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .expect("window is open");
    }

    /// Draws frames until the window satisfies `done`.
    fn wait_for_window(&mut self, what: &str, done: impl Fn(&Workspace) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let reached = self
                .window
                .update(&mut self.cx, |workspace, _, _| done(workspace))
                .expect("window is open");
            if reached {
                return;
            }
            assert!(Instant::now() < deadline, "never reached: {what}");
            // A real window is woken by what its sessions report; this loop
            // drives the frames itself and has nothing to wait on.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Draws frames until the daemon has the size of each terminal that
    /// shares the screen: a size is given to the program first, and comes
    /// back from there.
    fn wait_for_sizes(&mut self) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let settled = self
                .window
                .update(&mut self.cx, |window, _, cx| {
                    window.panes_have_their_size(cx)
                })
                .expect("window is open");
            if settled {
                return;
            }
            assert!(Instant::now() < deadline, "the sizes never settled");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Draws frames until every square of marble the window shows is there.
    fn wait_for_marble(&mut self) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let complete = self
                .window
                .update(&mut self.cx, |window, _, cx| window.has_its_marble(cx))
                .expect("window is open");
            if complete {
                // What came in last is drawn by one more frame.
                self.draw();
                return;
            }
            assert!(Instant::now() < deadline, "the marble was never drawn");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Draws frames until the screen of the session shown satisfies `done`.
    fn wait_until(&mut self, what: &str, done: impl Fn(&Snapshot) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let view = self.view();
            let (reached, text, failure) = self.cx.update(|cx| {
                let view = view.read(cx);
                (
                    done(&view.snapshot),
                    view.snapshot.text(),
                    view.failure().map(str::to_owned),
                )
            });
            if reached {
                return;
            }
            if let Some(reason) = failure {
                panic!("the session could not be shown: {reason}");
            }
            assert!(
                Instant::now() < deadline,
                "never reached: {what}; screen:\n{text}"
            );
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
        let view = self.view();
        let layout = self
            .cx
            .update(|cx| view.read(cx).layout)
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

    /// Presses the right button somewhere in the window.
    fn right_click_at(&mut self, position: Point<Pixels>) {
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }));
        self.draw();
    }

    fn press_button_at(&mut self, position: Point<Pixels>) {
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }));
    }

    fn release_button_at(&mut self, position: Point<Pixels>) {
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }));
    }

    fn press_button(&mut self, col: u16, row: u16) {
        let position = self.middle_of(col, row);
        self.press_button_at(position);
    }

    fn release_button(&mut self, col: u16, row: u16) {
        let position = self.middle_of(col, row);
        self.release_button_at(position);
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

    /// Presses and releases the left button somewhere in the window.
    fn click_at(&mut self, position: Point<Pixels>) {
        self.press_button_at(position);
        self.release_button_at(position);
    }

    /// Window position of a point given in cells from the origin of the
    /// grid: `(1.25, 0.5)` is in the left half of the second cell of the
    /// first row.
    fn in_cells(&mut self, (col, row): (f32, f32)) -> Point<Pixels> {
        let view = self.view();
        let layout = self
            .cx
            .update(|cx| view.read(cx).layout)
            .expect("a frame was drawn");
        point(
            layout.origin.x + layout.cell.width * col,
            layout.origin.y + layout.cell.height * row,
        )
    }

    /// Presses `button` on a point given in cells, for the `clicks`-th time
    /// in a row, with `modifiers` held.
    fn press_on(
        &mut self,
        at: (f32, f32),
        button: MouseButton,
        clicks: usize,
        modifiers: Modifiers,
    ) {
        let position = self.in_cells(at);
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers,
            click_count: clicks,
            first_mouse: false,
        }));
    }

    /// Releases `button` on a point given in cells.
    fn release_on(&mut self, at: (f32, f32), button: MouseButton, modifiers: Modifiers) {
        let position = self.in_cells(at);
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers,
            click_count: 1,
        }));
    }

    /// Presses the left button on `from`, moves the pointer to `to` and
    /// releases it there, with `modifiers` held all along. Both are given
    /// in cells.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32), modifiers: Modifiers) {
        self.press_on(from, MouseButton::Left, 1, modifiers);
        let position = self.in_cells(to);
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers,
        }));
        self.release_on(to, MouseButton::Left, modifiers);
    }

    /// Clicks `clicks` times in a row on a point given in cells.
    fn click_times(&mut self, at: (f32, f32), clicks: usize) {
        for count in 1..=clicks {
            self.press_on(at, MouseButton::Left, count, Modifiers::default());
            self.release_on(at, MouseButton::Left, Modifiers::default());
        }
    }

    /// The text selected in the terminal shown.
    fn selected(&mut self) -> Option<String> {
        let view = self.view();
        self.cx.update(|cx| view.read(cx).selected_text())
    }

    /// Whether a drag that selects makes the terminal scroll.
    fn scrolls_to_select(&mut self) -> bool {
        let view = self.view();
        self.cx.update(|cx| view.read(cx).is_scrolling_to_select())
    }

    /// Moves the pointer to a point given in cells, with the left button
    /// held.
    fn drag_on_to(&mut self, to: (f32, f32), modifiers: Modifiers) {
        let position = self.in_cells(to);
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers,
        }));
    }

    /// Lets the time go on, a frame after the other, until the terminal
    /// shows what `done` says.
    fn scroll_until(&mut self, what: &str, done: impl Fn(&Snapshot) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(&self.screen()) {
            assert!(Instant::now() < deadline, "never reached: {what}");
            self.cx.advance_clock(Duration::from_millis(40));
            self.draw();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Draws frames until the screen shown is the one the host holds, with
    /// everything sent to the host so far dealt with: a scroll that is on
    /// its way is not still to come. The host handles requests in the order
    /// it got them, and a frame it owes goes before the answer to a question
    /// asked after the change. So a question, then a frame drawn, brings the
    /// screen up to date; the screen is settled when a second round adds
    /// nothing.
    fn settle(&mut self) {
        let deadline = Instant::now() + TIMEOUT;
        let mut before = self.screen();
        loop {
            let view = self.view();
            let (reader, numbering) = self
                .cx
                .update(|cx| view.read(cx).host_barrier())
                .expect("the session shown numbers its lines");
            // Nothing is asked for in particular: the answer is the point.
            reader.read(numbering, 0..0).expect("the host answers");
            self.draw();
            let now = self.screen();
            if now == before {
                return;
            }
            assert!(Instant::now() < deadline, "the screen never settled");
            before = now;
        }
    }

    /// Draws frames until the primary selection holds something else than
    /// `before`: what is out of sight is read from the host first.
    fn primary_after(&mut self, before: Option<&str>) -> String {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            match self.primary() {
                Some(text) if Some(text.as_str()) != before => return text,
                _ => assert!(Instant::now() < deadline, "nothing was copied"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the primary selection holds.
    fn primary(&mut self) -> Option<String> {
        self.cx
            .update(|cx| cx.read_from_primary().and_then(|item| item.text()))
    }

    fn write_clipboard(&mut self, text: &str) {
        let item = ClipboardItem::new_string(text.to_owned());
        self.cx.update(|cx| cx.write_to_clipboard(item));
    }

    /// What the clipboard holds.
    fn clipboard(&mut self) -> Option<String> {
        self.cx
            .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    }

    /// Renders the current frame to an image.
    fn render(&mut self, name: &str) -> Rendering {
        let scale = self
            .cx
            .update_window(self.window.into(), |_, window, _| window.scale_factor())
            .expect("window is open");
        let view = self.view();
        let (cell, origin) = self
            .cx
            .update_window(self.window.into(), |_, window, cx| {
                let view = view.read(cx);
                let layout = view.layout.expect("a frame was drawn");
                (
                    measure_cell(&view.font, view.font_size * zoom::factor(), window),
                    layout.origin,
                )
            })
            .expect("window is open");
        let image = self.picture(name);
        Rendering {
            image,
            cell,
            origin,
            scale,
        }
    }

    /// Renders the current frame to an image, whether the window shows a
    /// terminal or not, and keeps it where `GYPAETE_SCREENSHOT_DIR` says.
    fn picture(&mut self, name: &str) -> image::RgbaImage {
        let image = self
            .cx
            .capture_screenshot(self.window.into())
            .expect("the frame renders to an image");
        if let Some(directory) = std::env::var_os("GYPAETE_SCREENSHOT_DIR") {
            let path = std::path::Path::new(&directory).join(format!("{name}.png"));
            image.save(&path).expect("screenshot is saved");
        }
        image
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // The sessions would otherwise run for as long as the tests do.
        if self.daemon.is_none() {
            self.start_daemon();
        }
        let socket = self.connector.runtime_dir.daemon_socket();
        if let Ok(client) = Client::connect(&socket, "test cleanup", |_| {}) {
            for session in client.list_sessions().unwrap_or_default() {
                let _ = client.close_session(&session.id);
            }
        }
        self.daemon = None;
        let _ = std::fs::remove_dir_all(self.connector.runtime_dir.path());
    }
}

fn start_daemon(connector: &Connector) -> Daemon {
    Daemon::start(daemon_config(connector)).expect("the daemon starts")
}

fn write_program(path: &std::path::Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;

    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory).expect("create a directory");
    }
    std::fs::write(path, script).expect("write the program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("make it a program");
}

/// What stands in for `gh`, where a test wrote it.
fn fake_gh(connector: &Connector) -> std::path::PathBuf {
    connector.runtime_dir.path().join("github").join("gh")
}

/// Starts hosts as [`ThreadLauncher`] does, where an agent that the daemon
/// starts by itself, by its name alone, is the one of the test: never that
/// of whoever runs it.
struct StandIns(std::path::PathBuf);

impl HostLauncher for StandIns {
    fn launch(&self, mut launch: Launch) -> Result<(), String> {
        let program = &mut launch.config.command.program;
        if program.as_deref() == Some(std::ffi::OsStr::new("claude")) {
            *program = Some(self.0.join("claude").into());
        }
        ThreadLauncher.launch(launch)
    }
}

/// What the daemon of a test is started with.
fn daemon_config(connector: &Connector) -> DaemonConfig {
    DaemonConfig {
        runtime_dir: connector.runtime_dir.clone(),
        launcher: Arc::new(StandIns(connector.runtime_dir.path().join("agents"))),
        // The program that goes with the window, when a test wrote one: the
        // daemon is then the build the window expects.
        program: connector
            .daemon_program
            .clone()
            .unwrap_or_else(|| "gypaete".into()),
        // Without the configuration of whoever runs the tests.
        git: Arc::new(
            GitCli::default()
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1"),
        ),
        // Nothing here goes to GitHub: a test that needs an answer of it
        // writes this program.
        forge: Arc::new(GhCli::new(fake_gh(connector))),
        data_dir: connector.runtime_dir.path().join("data"),
        others: None,
        // Those a test put there, and never those of whoever runs it.
        programs: Some(connector.runtime_dir.path().join("programs").into()),
        leaks: LeakTools::default(),
    }
}

fn open_window(
    cx: &mut HeadlessAppContext,
    connector: &Connector,
    options: &Options,
) -> WindowHandle<Workspace> {
    // The fonts of the window, and a theme that is kept nowhere.
    cx.update(|cx| {
        theme::install(None, cx);
        settings::install(None, cx);
        // The daemon of a test has no scanner, and only one test is about that.
        // The agents of most tests are scripts that only know a terminal: those
        // about conversations ask for them.
        settings::change(
            |settings| {
                settings.knows_no_scanner.insert(String::new());
                settings.conversations = false;
            },
            cx,
        );
    });
    let connection = connector.connect().expect("connect to the daemon");
    let connector = connector.clone();
    let window = cx
        .open_window(size(px(900.), px(190.)), |window, cx| {
            let metrics = Rc::new(RefCell::new(Metrics::new(Instant::now())));
            cx.new(|cx| {
                Workspace::new(
                    connector,
                    connection,
                    options,
                    metrics,
                    Failure::default(),
                    window,
                    cx,
                )
            })
        })
        .expect("window opens");
    activate(cx, window);
    window
}

/// The colors a terminal has in the theme the window opens with.
fn palette() -> Palette {
    Theme::Light.palette()
}

/// Gives a window the focus of the desktop, which a headless one does not
/// have by itself, and takes it from the window that had it.
fn activate(cx: &mut HeadlessAppContext, window: WindowHandle<Workspace>) {
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .expect("window is open");
    cx.run_until_parked();
}

/// A rendered window and what is needed to find the cells of its terminal.
struct Rendering {
    image: image::RgbaImage,
    cell: CellSize,
    /// Where the grid starts in the window.
    origin: Point<Pixels>,
    /// Image pixels per window pixel.
    scale: f32,
}

impl Rendering {
    /// Image position of a point given in cells from the grid's origin:
    /// `(1.5, 0.5)` is the center of the second cell of the first row.
    fn at(&self, col: f32, row: f32) -> (u32, u32) {
        let to_image = |window_pixels: Pixels| (window_pixels.as_f32() * self.scale) as u32;
        (
            to_image(self.origin.x + self.cell.width * col),
            to_image(self.origin.y + self.cell.height * row),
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
    let palette = palette();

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
    let background = palette().background;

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
    assert!(!rendering.cell_is(inverse_starts_at - 1, 0, palette().foreground));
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
    // What the terminal echoed while the line was typed.
    assert_eq!(harness.screen().row_text(0), "> hi You");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn control_keys_reach_the_program() {
    // Ctrl+C interrupts everything running in the terminal: `cat`, which
    // ends, and the shell, which says so instead of ending because it traps
    // the signal.
    let mut harness = Harness::start(
        r#"trap 'printf "interrupted\r\n"' INT; printf 'ready\r\n'; cat; read -r _"#,
    );
    // Not before the shell listens for the signal: it would end with `cat`.
    harness.wait_for_cursor(0, 1);
    harness.press("a");
    harness.wait_for_cursor(1, 1);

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
    // OSC 52 carries the text in base64: this is "gypaete". The program
    // waits for a key first: a copy is passed on to the clients attached to
    // the session when it is made, and a window attaches a moment after it
    // asked for the session.
    let mut harness =
        Harness::start(r"read -r _; printf '\033]52;c;Z3lwYWV0ZQ==\007done\r\n'; read -r _");
    harness.press("enter");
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
fn the_place_in_the_history_of_a_session_is_kept_while_another_is_shown() {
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
    let left = harness.screen().text();

    // What is typed goes to the session shown: it brings no other back.
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.press("x");
    harness.wait_until("the key reaches the second session", |snapshot| {
        snapshot.row_text(0) == "twox"
    });

    harness.press("ctrl-tab");
    harness.wait_until("the first session is shown again", |snapshot| {
        snapshot.text().contains("line 5")
    });
    let screen = harness.screen();
    assert_eq!(screen.display_offset, 3);
    assert_eq!(screen.text(), left);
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
fn text_is_selected_with_the_mouse_and_copied() {
    let mut harness = Harness::start(r"printf 'hello world\r\nsecond line\r\n'; read -r _");
    harness.wait_for_cursor(0, 2);
    assert_eq!(harness.selected(), None);

    // From the left half of the first cell to the right half of the sixth:
    // the word and the blank after it.
    harness.drag((0.25, 0.5), (5.75, 0.5), Modifiers::default());
    assert_eq!(harness.selected().as_deref(), Some("hello "));
    // Released, it is the primary selection, and not yet in the clipboard.
    assert_eq!(harness.primary().as_deref(), Some("hello "));
    assert_eq!(harness.clipboard(), None);

    // It is drawn as one band in the colors of the terminal reversed, and
    // nothing else is.
    harness.draw();
    let screen = harness.screen();
    let rendering = harness.render("text_is_selected_with_the_mouse_and_copied");
    assert!(rendering.cell_is(5, 0, screen.foreground));
    assert_eq!(rendering.ink(0, 11, 40, screen.background), 0);
    assert!(
        rendering.ink(0, 0, 5, screen.foreground) > 20,
        "the text shows on the band"
    );
    assert_eq!(rendering.ink(1, 11, 40, screen.background), 0);

    harness.press("ctrl-shift-c");
    assert_eq!(harness.clipboard().as_deref(), Some("hello "));

    // Over two rows, backwards, to the end of the first one: what only
    // fills the row is not copied.
    harness.drag((2.75, 1.5), (6.25, 0.5), Modifiers::default());
    assert_eq!(harness.selected().as_deref(), Some("world\nsec"));
    assert_eq!(harness.primary().as_deref(), Some("world\nsec"));
    // The clipboard only changes when it is asked to.
    assert_eq!(harness.clipboard().as_deref(), Some("hello "));

    // A click that selects nothing: nothing is selected any more, and the
    // primary selection is left as it was.
    harness.click_times((3.25, 1.5), 1);
    assert_eq!(harness.selected(), None);
    assert_eq!(harness.primary().as_deref(), Some("world\nsec"));
    harness.draw();
    let rendering = harness.render("text_is_selected_with_the_mouse_and_copied_after");
    assert!(rendering.cell_is(5, 0, screen.background));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_second_click_selects_a_word_and_a_third_its_line() {
    let mut harness = Harness::start(r"printf 'see src/main.rs:42 for it\r\nnext\r\n'; read -r _");
    harness.wait_for_cursor(0, 2);

    harness.click_times((8.5, 0.5), 2);
    assert_eq!(harness.selected().as_deref(), Some("src/main.rs:42"));
    assert_eq!(harness.primary().as_deref(), Some("src/main.rs:42"));

    harness.click_times((8.5, 0.5), 3);
    assert_eq!(
        harness.selected().as_deref(),
        Some("see src/main.rs:42 for it")
    );
    assert_eq!(
        harness.primary().as_deref(),
        Some("see src/main.rs:42 for it")
    );

    // A word that is dragged from grows by whole words.
    harness.press_on((1.5, 0.5), MouseButton::Left, 2, Modifiers::default());
    let position = harness.in_cells((6.5, 0.5));
    harness.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }));
    harness.release_on((6.5, 0.5), MouseButton::Left, Modifiers::default());
    assert_eq!(harness.selected().as_deref(), Some("see src/main.rs:42"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_selection_goes_away_with_the_text_it_was_made_on() {
    let mut harness = Harness::start(concat!(
        r"printf 'hello world\r\n'; read -r _; printf 'more\r\n'; read -r _; ",
        r"printf '\033[1;1HHELLO'; read -r _",
    ));
    harness.wait_for_cursor(0, 1);
    harness.drag((0.25, 0.5), (4.75, 0.5), Modifiers::default());
    assert_eq!(harness.selected().as_deref(), Some("hello"));

    // The screen changes elsewhere: what is selected still is.
    harness.press("enter");
    harness.wait_until("the program printed more", |snapshot| {
        snapshot.text().contains("more")
    });
    assert_eq!(harness.selected().as_deref(), Some("hello"));

    // The program writes over the text that is selected.
    harness.press("enter");
    harness.wait_until("the program wrote over the first row", |snapshot| {
        snapshot.row_text(0) == "HELLO world"
    });
    assert_eq!(harness.selected(), None);
    // Nothing to copy any more: the clipboard is not written to.
    harness.press("ctrl-shift-c");
    assert_eq!(harness.clipboard(), None);
}

/// Prints `line 1` to `line 500`, then waits for lines to be typed, and
/// runs what follows after the first one.
macro_rules! five_hundred_lines {
    ($then:literal) => {
        concat!(
            r"i=1; while [ $i -le 500 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
            "read -r _; ",
            $then,
            "; read -r _"
        )
    };
}

/// The lines `line <first>` to `line <last>`, as they are copied.
fn numbered_lines(first: usize, last: usize) -> String {
    let lines: Vec<String> = (first..=last).map(|line| format!("line {line}")).collect();
    lines.join("\n")
}

const SHIFT: Modifiers = Modifiers {
    shift: true,
    control: false,
    alt: false,
    platform: false,
    function: false,
};

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_drag_past_the_top_scrolls_and_selects_until_it_is_released() {
    let mut harness = Harness::start(five_hundred_lines!(":"));
    harness.wait_until("the last line", |screen| {
        screen.text().ends_with("line 500")
    });
    let rows = harness.screen().size.rows;
    let last = f32::from(rows) - 1.5;

    harness.press_on((7.9, last), MouseButton::Left, 1, Modifiers::default());
    harness.drag_on_to((0.2, 3.5), Modifiers::default());
    assert!(!harness.scrolls_to_select(), "not from inside the grid");
    // Above the terminal, where the window has something else.
    harness.drag_on_to((0.2, -1.5), Modifiers::default());
    assert!(harness.scrolls_to_select());
    harness.scroll_until("some way back", |screen| screen.display_offset >= 40);
    // Back inside, it stops: time goes on, and nothing moves.
    harness.drag_on_to((0.2, 0.5), Modifiers::default());
    assert!(!harness.scrolls_to_select());
    // What was asked of the host before is over once it has answered.
    harness.settle();
    let stopped = harness.screen();
    harness.cx.advance_clock(Duration::from_secs(2));
    harness.settle();
    assert_eq!(harness.screen().display_offset, stopped.display_offset);

    // What is on the screen is highlighted to its last row.
    let rendering = harness.render("a_drag_past_the_top_scrolls_and_selects");
    assert!(rendering.cell_is(20, rows - 1, stopped.foreground));

    harness.release_on((0.2, 0.5), MouseButton::Left, Modifiers::default());
    let first: usize = stopped.row_text(0)["line ".len()..]
        .parse()
        .expect("a number");
    assert!(first < 500 - usize::from(rows));
    let copied = harness.primary_after(None);
    assert_eq!(copied, numbered_lines(first, 500));
    assert_eq!(harness.selected().as_deref(), Some(copied.as_str()));

    // Further away, to the very first line, where there is nothing more to
    // scroll to: nothing runs any more, with the button still held.
    harness.press_on((7.9, 5.5), MouseButton::Left, 1, Modifiers::default());
    harness.drag_on_to((0.2, -30.), Modifiers::default());
    harness.scroll_until("the first line", |screen| screen.row_text(0) == "line 1");
    harness.cx.advance_clock(Duration::from_millis(100));
    harness.draw();
    assert!(!harness.scrolls_to_select());
    // And down again, past the bottom.
    harness.drag_on_to((30., f32::from(rows) + 20.), Modifiers::default());
    assert!(harness.scrolls_to_select());
    harness.scroll_until("the last line", |screen| screen.display_offset == 0);
    harness.release_on(
        (30., f32::from(rows) + 20.),
        MouseButton::Left,
        Modifiers::default(),
    );
    assert!(!harness.scrolls_to_select());
    let copied = harness.primary_after(Some(&copied));
    assert!(copied.ends_with("line 499\nline 500\n"), "{copied:?}");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_drag_stops_scrolling_when_its_terminal_is_not_shown_any_more() {
    let mut harness = Harness::start(five_hundred_lines!(":"));
    harness.wait_until("the last line", |screen| {
        screen.text().ends_with("line 500")
    });
    harness.press_on((7.9, 5.5), MouseButton::Left, 1, Modifiers::default());
    harness.drag_on_to((0.2, -0.3), Modifiers::default());
    assert!(harness.scrolls_to_select());
    let first = harness.view();

    // Another session takes its place, with the button still held.
    harness.start_session("printf other; read -r _");
    harness.wait_until("the other session", |screen| screen.text() == "other");
    for _ in 0..200 {
        harness.cx.advance_clock(Duration::from_millis(40));
        harness.draw();
    }
    let scrolls = harness
        .cx
        .update(|cx| first.read(cx).is_scrolling_to_select());
    assert!(!scrolls);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_selection_is_kept_while_the_wheel_scrolls_and_shift_extends_it() {
    let mut harness = Harness::start(five_hundred_lines!(":"));
    harness.wait_until("the last line", |screen| {
        screen.text().ends_with("line 500")
    });
    let rows = harness.screen().size.rows;
    let last = f32::from(rows) - 1.5;
    harness.drag((5.2, last), (7.8, last), Modifiers::default());
    assert_eq!(harness.selected().as_deref(), Some("500"));

    // Out of sight: nothing is highlighted, and it can still be copied.
    harness.turn_wheel(2, 1, 400.);
    harness.wait_until("scrolled back", |screen| screen.display_offset == 400);
    let top = harness.screen().row_text(0);
    let first: usize = top["line ".len()..].parse().expect("a number");
    let rendering = harness.render("a_selection_is_kept_while_the_wheel_scrolls");
    let background = harness.screen().background;
    assert_eq!(rendering.ink(rows - 2, 10, 40, background), 0);
    harness.press("ctrl-shift-c");
    let deadline = Instant::now() + TIMEOUT;
    while harness.clipboard().as_deref() != Some("500") {
        assert!(Instant::now() < deadline, "it was never copied");
        harness.draw();
    }

    // Extended to there, from where it started.
    harness.press_on((0.2, 0.5), MouseButton::Left, 1, SHIFT);
    harness.release_on((0.2, 0.5), MouseButton::Left, SHIFT);
    let copied = harness.primary_after(Some("500"));
    assert_eq!(copied, numbered_lines(first, 499) + "\nline ");

    // The wheel, during a drag: the text comes to the pointer.
    harness.press_on((0.2, 0.5), MouseButton::Left, 1, Modifiers::default());
    harness.turn_wheel(0, 3, -10.);
    harness.wait_until("scrolled down", |screen| screen.display_offset == 390);
    harness.drag_on_to((0.2, 0.6), Modifiers::default());
    harness.release_on((0.2, 0.6), MouseButton::Left, Modifiers::default());
    let copied = harness.primary_after(Some(&copied));
    assert_eq!(copied, numbered_lines(first, first + 9));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_word_is_taken_whole_past_the_edge_of_the_screen() {
    // One line without a blank, far longer than what the window shows.
    let mut harness = Harness::start(concat!(
        r"printf 'before\r\nsee '; printf '%05000d' 7; printf ' end\r\n'; ",
        r"i=0; while [ $i -lt 9 ]; do printf 'after\r\n'; i=$((i + 1)); done; read -r _",
    ));
    harness.wait_until("all of it", |screen| {
        screen.cursor.is_some_and(|cursor| cursor.col == 0) && screen.text().ends_with("after")
    });
    harness.turn_wheel(2, 1, 12.);
    harness.wait_until("scrolled back", |screen| screen.display_offset == 12);
    harness.click_times((6.5, 4.5), 2);
    let word = harness.primary_after(None);
    assert_eq!(word, format!("{:05000}", 7));
    harness.click_times((6.5, 4.5), 3);
    // The second of the three clicks copied the word again.
    let line = harness.primary_after(Some(&word));
    assert_eq!(line, format!("see {word} end"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_was_written_over_out_of_sight_is_not_copied() {
    // The program writes over the last line, which the window does not show.
    let mut harness = Harness::start(five_hundred_lines!(r"printf '\033[2A\rLINE\r\n\n'"));
    harness.wait_until("the last line", |screen| {
        screen.text().ends_with("line 500")
    });
    let last = f32::from(harness.screen().size.rows) - 1.5;
    harness.drag((7.8, last), (0.2, last), Modifiers::default());
    assert_eq!(harness.primary().as_deref(), Some("line 500"));
    let view = harness.view();
    harness.press("enter");
    harness.cx.update(|cx| {
        // Before the window hears of what the program wrote.
        let view = view.read(cx);
        assert_eq!(view.snapshot.display_offset, 0);
    });
    harness.turn_wheel(2, 1, 100.);
    harness.wait_until("scrolled back", |screen| screen.display_offset >= 100);
    std::thread::sleep(Duration::from_millis(100));

    harness.press("ctrl-shift-c");
    let deadline = Instant::now() + TIMEOUT;
    while harness.selected().is_some() {
        assert!(Instant::now() < deadline, "the selection stayed");
        harness.draw();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(harness.clipboard(), None);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_selection_is_over_when_the_terminal_changes_under_it() {
    for (what, then) in [
        ("history", five_hundred_lines!(r"printf '\033[3Jdone'")),
        (
            "alternate",
            five_hundred_lines!(r"printf '\033[?1049hdone'"),
        ),
        ("size", five_hundred_lines!("printf done")),
    ] {
        let mut harness = Harness::start(then);
        harness.wait_until("the last line", |screen| {
            screen.text().ends_with("line 500")
        });
        harness.turn_wheel(2, 1, 100.);
        harness.wait_until("scrolled back", |screen| screen.display_offset == 100);
        harness.drag((0.2, 3.5), (3.8, 3.5), Modifiers::default());
        assert_eq!(harness.selected().as_deref(), Some("line"));
        if what == "size" {
            harness.resize(700., 500.);
            harness.wait_until("the other size", |screen| screen.size.cols < 85);
        }
        harness.press("enter");
        harness.wait_until("the program went on", |screen| {
            screen.text().contains("done")
        });
        assert_eq!(harness.selected(), None, "{what}");
        harness.press("ctrl-shift-c");
        harness.draw();
        assert_eq!(harness.clipboard(), None, "{what}");
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn shift_and_a_click_extend_even_when_the_program_has_the_mouse() {
    let mut harness = Harness::start(
        r"printf '\033[?1002h\033[?1006hready to go\r\n\nmore of it\r\n'; read -r _",
    );
    harness.wait_for_cursor(0, 3);
    harness.drag((0.2, 0.5), (4.8, 0.5), SHIFT);
    assert_eq!(harness.primary().as_deref(), Some("ready"));
    harness.press_on((3.8, 2.5), MouseButton::Left, 1, SHIFT);
    harness.release_on((3.8, 2.5), MouseButton::Left, SHIFT);
    assert_eq!(harness.primary().as_deref(), Some("ready to go\n\nmore"));
    // Dragged, it selects anew: nothing else does for such a program.
    harness.drag((6.2, 0.5), (7.8, 0.5), SHIFT);
    assert_eq!(harness.primary().as_deref(), Some("to"));
    assert_eq!(
        harness.screen().row_text(3),
        "",
        "the program heard nothing"
    );
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn shift_keeps_the_mouse_from_a_program_that_asked_for_it() {
    // The program asks for presses, releases and drags. What the terminal
    // sends it is echoed on the second row.
    let mut harness = Harness::start(r"printf '\033[?1002h\033[?1006hready\r\n'; read -r _");
    harness.wait_for_cursor(0, 1);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };

    // With Shift held, the mouse selects and the program hears nothing.
    harness.drag((0.25, 0.5), (4.75, 0.5), shift);
    assert_eq!(harness.selected().as_deref(), Some("ready"));
    assert_eq!(harness.primary().as_deref(), Some("ready"));

    // Without it, the mouse is the program's: nothing new is selected, and
    // the program is told, which writes on the screen but not over what is
    // selected.
    harness.drag((0.25, 0.5), (2.75, 0.5), Modifiers::default());
    harness.wait_until("only the second drag is reported", |snapshot| {
        snapshot.row_text(1) == "^[[<0;1;1M^[[<32;3;1M^[[<0;3;1m"
    });
    assert_eq!(harness.selected().as_deref(), Some("ready"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_middle_click_pastes_the_primary_selection() {
    let mut harness =
        Harness::start(r#"printf '> '; read -r line; printf '[%s]\r\n' "$line"; read -r _"#);
    harness.wait_for_cursor(2, 0);
    harness.cx.update(|cx| {
        cx.write_to_primary(ClipboardItem::new_string("from elsewhere".to_owned()));
        cx.write_to_clipboard(ClipboardItem::new_string("not this".to_owned()));
    });

    harness.press_on((10.5, 3.5), MouseButton::Middle, 1, Modifiers::default());
    harness.release_on((10.5, 3.5), MouseButton::Middle, Modifiers::default());
    harness.press("enter");

    harness.wait_until("the program echoes the pasted line", |snapshot| {
        snapshot.row_text(1) == "[from elsewhere]"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_key_that_copies_never_interrupts_the_program() {
    let mut harness = Harness::start(concat!(
        r#"trap 'printf "interrupted\r\n"' INT; printf '> '; read -r line; "#,
        r#"printf '[%s]\r\n' "$line"; read -r _"#,
    ));
    harness.wait_for_cursor(2, 0);

    // Nothing is selected: the key does nothing, and above all it is not
    // the Control-C that it holds.
    harness.press("ctrl-shift-c o k enter");

    harness.wait_until("the program echoes the line", |snapshot| {
        snapshot.row_text(1) == "[ok]"
    });
    assert!(!harness.screen().text().contains("interrupted"));
    assert_eq!(harness.clipboard(), None);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_program_is_told_when_its_terminal_gains_and_loses_the_focus() {
    // The program asks to be told once a key was pressed, so that what it
    // asked for is not in the first screen the window gets. What the
    // terminal sends it is echoed on the third row.
    let mut harness =
        Harness::start(r"printf '> '; read -r _; printf '\033[?1004hready\r\n'; read -r _");
    harness.wait_for_cursor(2, 0);
    harness.press("enter");
    harness.wait_for_cursor(0, 2);
    let first = harness.view();
    let focused = |harness: &mut Harness, view: &Entity<TerminalView>| {
        harness.draw();
        harness.cx.update(|cx| view.read(cx).focused)
    };
    assert!(focused(&mut harness, &first));
    // Asking to be told is not a change of the focus: nothing is sent.
    assert_eq!(harness.screen().row_text(2), "");

    // Another session is shown: the keys are for it now.
    harness.start_session("printf two; cat");
    harness.wait_until("the second session is shown", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    assert!(!focused(&mut harness, &first));
    harness.press("ctrl-shift-tab");
    harness.wait_until(
        "the first session lost the focus and has it again",
        |snapshot| snapshot.row_text(2) == "^[[O^[[I",
    );
    assert!(focused(&mut harness, &first));

    // A prompt of the window takes the keys, and gives them back.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is open", |window| window.prompt.is_some());
    harness.wait_until("the prompt took the focus", |snapshot| {
        snapshot.row_text(2) == "^[[O^[[I^[[O"
    });
    harness.press("escape");
    harness.wait_until("the terminal has the focus again", |snapshot| {
        snapshot.row_text(2) == "^[[O^[[I^[[O^[[I"
    });

    // Another window of the desktop becomes the one that is typed in, and
    // then this one again.
    let other = open_window(&mut harness.cx, &harness.connector, &Options::default());
    harness.wait_until("the window lost the focus", |snapshot| {
        snapshot.row_text(2) == "^[[O^[[I^[[O^[[I^[[O"
    });
    assert!(!focused(&mut harness, &first));
    harness
        .cx
        .update_window(other.into(), |_, window, _| window.remove_window())
        .expect("the other window is open");
    let window = harness.window;
    activate(&mut harness.cx, window);
    harness.wait_until("the window has the focus again", |snapshot| {
        snapshot.row_text(2) == "^[[O^[[I^[[O^[[I^[[O^[[I"
    });

    // The cursor of a terminal without the focus is hollow: its middle is
    // the background.
    let screen = harness.screen();
    let cursor = screen.cursor.expect("the cursor is shown");
    let with = harness.render("focus_with");
    assert!(with.cell_is(cursor.col, cursor.row, cursor.color));
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is open again", |window| window.prompt.is_some());
    harness.wait_until("the prompt took the focus again", |snapshot| {
        snapshot.row_text(2).ends_with("^[[O")
    });
    let screen = harness.screen();
    let cursor = screen.cursor.expect("the cursor is shown");
    let without = harness.render("focus_without");
    // What is asked is over a veil, which is on the background too.
    let color = |col: u16| {
        let (x, y) = without.at(f32::from(col) + 0.5, f32::from(cursor.row) + 0.5);
        without.image.get_pixel(x, y).0
    };
    assert_eq!(color(cursor.col), color(cursor.col + 2));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_program_that_listens_for_the_focus_is_told_by_a_window_that_opens_on_it() {
    // The program asks once a key was pressed: the window that is open then
    // has nothing to tell it, the focus does not move.
    let mut harness =
        Harness::start(r"printf '> '; read -r _; printf '\033[?1004hready\r\n'; read -r _");
    harness.wait_for_cursor(2, 0);
    harness.press("enter");
    harness.wait_for_cursor(0, 2);

    // The window goes without a word. The one that opens on the session
    // says that the terminal has the focus, once: the last the program
    // heard from a window could be that it lost it.
    harness.reopen_window();
    harness.wait_until("the program is told that it has the focus", |snapshot| {
        snapshot.row_text(2) == "^[[I"
    });
    harness.press("x");
    harness.wait_until("and only once", |snapshot| snapshot.row_text(2) == "^[[Ix");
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

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn several_sessions_run_side_by_side() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });

    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.wait_for_window("both sessions are listed", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });

    // What is typed goes to the session shown, and to no other.
    harness.press("x");
    harness.wait_until("the key reaches the second session", |snapshot| {
        snapshot.row_text(0) == "twox"
    });
    harness.press("ctrl-tab");
    harness.wait_until("the first session is shown again", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.press("ctrl-shift-tab");
    harness.wait_until("then the second", |snapshot| snapshot.row_text(0) == "twox");

    // Both are tabs of the one place there is, which is what the list
    // shows: a click on its tab shows the first session.
    assert_eq!(harness.rows(), [Row::Terminals]);
    let first = harness.tab(0);
    harness.click_on(&first);
    harness.wait_until("the session that was clicked", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.wait_for_window("the first session is selected", |window| {
        window.selected() == Some(&window.sessions[0].id)
    });

    // The list is drawn beside the terminal, which starts further right,
    // and the tabs above it.
    let rendering = harness.render("several_sessions_run_side_by_side");
    let background = palette().background;
    assert!(rendering.origin.x > px(252.));
    assert!(rendering.origin.y >= px(30.));
    assert!(rendering.ink(0, 0, 2, background) > 20, "the terminal");
    let list = (0..rendering.at(0., 0.).0)
        .flat_map(|x| (0..40).map(move |y| (x, y)))
        .filter(|&(x, y)| !close(rendering.image.get_pixel(x, y).0, background))
        .count();
    assert!(list > 100, "the list of places");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn closing_the_window_leaves_the_sessions_running() {
    let mut harness = Harness::start(concat!(
        r"printf '\033[?1049h\033[?1000h\033[1;31mred\033[0m and plain\r\n> '; ",
        r#"read -r line; printf 'got %s' "$line"; read -r _"#,
    ));
    harness.wait_for_cursor(2, 1);
    let before = harness.screen();
    assert_eq!(before.row_text(0), "red and plain");

    // The window goes; another one opens on the same daemon.
    harness.reopen_window();
    harness.wait_until("the session is shown again", |snapshot| {
        !snapshot.cells.is_empty()
    });
    assert_eq!(
        harness.screen(),
        before,
        "the screen is exactly what it was"
    );
    assert!(
        before
            .modes
            .contains(Modes::ALT_SCREEN | Modes::MOUSE_CLICK)
    );

    // And the program is still there to answer.
    harness.press("o k enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(1) == "> ok" && snapshot.row_text(2) == "got ok"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_window_finds_its_sessions_again_when_the_daemon_restarts() {
    let mut harness = Harness::start(concat!(
        r"printf '\033[?1049hbefore\r\n> '; ",
        r#"read -r line; printf 'got %s' "$line"; read -r _"#,
    ));
    harness.wait_for_cursor(2, 1);
    let before = harness.screen();

    // No daemon, and this window is not allowed to start one: it says so,
    // and keeps showing the last screen it had.
    harness.stop_daemon();
    harness.wait_for_window("the window knows it is disconnected", |window| {
        window.disconnected().is_some()
    });
    assert_eq!(harness.screen(), before);
    // What is typed meanwhile goes nowhere.
    harness.press("x");

    harness.start_daemon();
    // Any key asks to try again.
    harness.press("y");
    harness.wait_for_window("the window is connected again", |window| {
        window.disconnected().is_none() && window.sessions.len() == 1
    });

    harness.press("o k enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(1) == "> ok" && snapshot.row_text(2) == "got ok"
    });
    assert_eq!(harness.screen().row_text(0), "before");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_session_whose_program_ended_stays_until_it_is_closed() {
    let mut harness = Harness::start("printf bye; exit 3");
    harness.wait_for_window("the exit is known", |window| {
        window
            .sessions
            .first()
            .is_some_and(|session| session.exit == Some(Exit { code: Some(3) }))
    });
    harness.wait_until("the last screen is still shown", |snapshot| {
        snapshot.row_text(0) == "bye"
    });

    harness.press("ctrl-shift-w");
    harness.wait_for_window("the session is gone", |window| {
        window.sessions.is_empty() && window.shown_view().is_none()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_session_is_closed_from_its_menu_and_asked_about_while_its_program_runs() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let first = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions[0].id.clone()
        })
        .expect("window is open");
    let question = Said::Closing(first.clone());

    // A right click on its tab opens a menu, and a key closes it without
    // reaching the program.
    let tab = harness.tab(0);
    harness.right_click_on(&tab);
    harness.wait_for_window("the menu of the session is open", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == [Action::CloseSession(first.clone())])
    });
    harness.render("session_menu");
    harness.press("x");
    harness.wait_for_window("a key closes the menu", |window| window.menu.is_none());

    // So does a click elsewhere, and what is typed next is for the program,
    // even when there was nothing under that click.
    harness.right_click_on(&tab);
    harness.wait_for_window("the menu is open again", |window| window.menu.is_some());
    harness.click_at(NOTHING);
    harness.wait_for_window("a click closes the menu", |window| window.menu.is_none());
    harness.press("y");
    harness.wait_until("only the second key reached the program", |snapshot| {
        snapshot.row_text(0) == "oney"
    });

    // The program runs: closing its session is asked first, from the menu
    // as with the keys, and a key that is not Enter keeps it.
    let clicked = harness.right_click_on(&tab);
    harness.wait_for_window("the menu is open once more", |window| window.menu.is_some());
    harness.click_at(clicked + point(px(20.), px(18.)));
    harness.wait_for_window("the menu asks", |window| {
        window.menu.is_none() && window.said.as_ref() == Some(&question)
    });
    harness.render("session_closing_asked");
    harness.press("x");
    harness.wait_for_window("the question is closed", |window| window.said.is_none());
    harness.press("ctrl-shift-w");
    harness.wait_for_window("the keys ask", |window| {
        window.said.as_ref() == Some(&question)
    });
    harness.press("x z");
    harness.wait_until("the program is still there", |snapshot| {
        snapshot.row_text(0) == "oneyz"
    });

    // Enter closes it. The line of the terminals stays, and starts another.
    harness.press("ctrl-shift-w enter");
    harness.wait_for_window("the session is closed", |window| {
        window.sessions.is_empty() && window.selected().is_none()
    });
    assert_eq!(harness.rows(), [Row::Terminals]);
    harness.click_on("new-terminal");
    harness.wait_for_window("another session is started", |window| {
        window.sessions.len() == 1 && window.selected() == Some(&window.sessions[0].id)
    });
    // And so does the `+` of the tabs, which has one thing to start where
    // no agent is offered.
    harness.click_on("new-tab");
    harness.wait_for_window("a second one is started beside it", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    harness.press("ctrl-shift-w enter");
    harness.wait_for_window("it is closed, and the one beside it is shown", |window| {
        window.sessions.len() == 1 && window.selected() == Some(&window.sessions[0].id)
    });

    // A question about a session that someone else closes goes away.
    harness.press("ctrl-shift-w");
    harness.wait_for_window("closing it is asked", |window| {
        matches!(window.said, Some(Said::Closing(_)))
    });
    let socket = harness.connector.runtime_dir.daemon_socket();
    let other = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let shown = other.list_sessions().expect("list the sessions")[0]
        .id
        .clone();
    other.close_session(&shown).expect("the session closes");
    harness.wait_for_window("nothing is asked any more", |window| {
        window.sessions.is_empty() && window.said.is_none()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_program_that_cannot_be_started_says_why() {
    let mut harness = Harness::with_program(&["gypaete-no-such-program"]);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        let view = harness.view();
        let failure = harness
            .cx
            .update(|cx| view.read(cx).failure().map(str::to_owned));
        if let Some(reason) = failure {
            assert_eq!(reason, "program not found: \"gypaete-no-such-program\"");
            break;
        }
        assert!(Instant::now() < deadline, "the failure was never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.wait_for_window("no session was left behind", |window| {
        window.sessions.is_empty()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_session_closed_while_the_window_was_away_is_no_longer_shown() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.start_session("printf two; read -r _");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.wait_for_window("the second session is selected", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    let shown = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.selected().cloned())
        .expect("window is open")
        .expect("a session is selected");

    harness.stop_daemon();
    harness.wait_for_window("the window knows it is disconnected", |window| {
        window.disconnected().is_some()
    });
    // Someone else closes the session shown, through the next daemon.
    harness.start_daemon();
    let socket = harness.connector.runtime_dir.daemon_socket();
    let other = Client::connect(&socket, "another client", |_| {}).expect("connect to the daemon");
    other.close_session(&shown).expect("the session closes");

    harness.press("y");
    harness.wait_for_window("the window is connected again", |window| {
        window.disconnected().is_none() && window.sessions.len() == 1
    });
    harness.wait_until("the session that is left is shown", |snapshot| {
        snapshot.row_text(0) == "one"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_typed_while_a_session_opens_is_not_lost() {
    let mut harness = Harness::start(r#"read -r line; printf 'got %s' "$line"; read -r _"#);
    // Without waiting for anything: the daemon has not answered yet. Text
    // and keys take different paths, and both must be kept, in order.
    harness.press("o x backspace k enter");
    harness.wait_until("the program got the whole line", |snapshot| {
        snapshot.text().contains("got ok")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_list_follows_what_agents_report() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.wait_for_window("both sessions are listed", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    let first = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions[0].id.clone()
        })
        .expect("window is open");

    // The agent of the session that is not shown starts to work: the list
    // says so, and nobody is interrupted for it.
    let gold = Rgb::from_hex(0xc2_95_3f);
    let working = Rgb::from_hex(0x35_5c_8a);
    let done = Rgb::from_hex(0x35_70_5f);
    // What is of a colour in the list, then above the terminal: the mark
    // of the place, then that of the tab.
    let marks = |harness: &mut Harness, name: &str, color: Rgb| {
        let rendering = harness.render(name);
        let (left, top) = rendering.at(0., 0.);
        let of_that_color = |x, y| close(rendering.image.get_pixel(x, y).0, color);
        let list = (0..left)
            .flat_map(|x| (0..160).map(move |y| (x, y)))
            .filter(|&(x, y)| of_that_color(x, y))
            .count();
        let tabs = (left..rendering.image.width())
            .flat_map(|x| (0..top).map(move |y| (x, y)))
            .filter(|&(x, y)| of_that_color(x, y))
            .count();
        (list, tabs)
    };
    assert_eq!(marks(&mut harness, "status_none", gold), (0, 0));
    harness.report(&first, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.wait_for_window("the agent is at work", |window| {
        window.sessions[0].status == Status::Working
    });
    // On the line of the place that is shown, only what waits keeps its
    // color.
    let (list, tabs) = marks(&mut harness, "status_working", working);
    assert!(
        list == 0 && tabs > 10,
        "{list} in the list, {tabs} on the tab"
    );

    // It asks for something: the user is told, wherever they look.
    harness.report(
        &first,
        AgentEvent::new(AgentEventKind::Blocked)
            .detail("Bash: Run the tests of the whole workspace, then the linter"),
    );
    harness.wait_for_window("the user is told that it waits", |window| {
        window.notices.len() == 1
    });
    let (list, tabs) = marks(&mut harness, "status_waiting", gold);
    assert!(
        list > 10 && tabs > 10,
        "{list} in the list, {tabs} on the tab"
    );
    assert_eq!(marks(&mut harness, "status_waiting", working), (0, 0));

    harness.report(&first, AgentEvent::new(AgentEventKind::Unblocked));
    harness.report(
        &first,
        AgentEvent::new(AgentEventKind::TurnEnded).detail("All tests pass."),
    );
    harness.wait_for_window("the user is told that it is done", |window| {
        window.notices.len() == 2
    });
    let (list, tabs) = marks(&mut harness, "status_done", done);
    assert!(
        list == 0 && tabs > 10,
        "{list} in the list, {tabs} on the tab"
    );
    let notices = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.notices.clone())
        .expect("window is open");
    let told: Vec<(&str, &str)> = notices
        .iter()
        .map(|notice| (notice.title.as_str(), notice.body.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            (
                "sh is waiting for you",
                "Bash: Run the tests of the whole workspace, then the linter",
            ),
            ("sh is done", "All tests pass."),
        ]
    );

    // Answering a notification leads to the session it was about.
    harness
        .window
        .update(&mut harness.cx, |window, gpui_window, cx| {
            window.notification_clicked(&notices[1].about.tag(), gpui_window, cx);
        })
        .expect("window is open");
    harness.wait_until("the session of the notification", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.wait_for_window("it is selected", |window| {
        window.selected() == Some(&window.sessions[0].id)
    });

    // And so does the line of a session in the menu of the icon. One that
    // is gone meanwhile leaves the window on what it shows.
    let second = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions[1].id.clone()
        })
        .expect("window is open");
    for shown in [second.clone(), SessionId::new("gone")] {
        ask(&mut harness, WindowRequest::Show(Some(shown)));
        harness.wait_for_window("the session of the menu", |window| {
            window.selected() == Some(&second)
        });
    }

    // Hidden by the icon, the window is closed and its sessions go on.
    ask(&mut harness, WindowRequest::Hide);
    harness.cx.run_until_parked();
    let window = harness.window;
    assert!(window.update(&mut harness.cx, |_, _, _| ()).is_err());
    let (connector, options) = (harness.connector.clone(), Options::default());
    harness.window = open_window(&mut harness.cx, &connector, &options);
    harness.wait_for_window("the sessions are there", |window| {
        window.sessions.len() == 2
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_window_says_what_is_looked_at_and_leaves_the_rest_to_the_icon() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.wait_for_window("both sessions are listed", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    let [first, second] =
        harness.act_for(|window| [0, 1].map(|index| window.sessions[index].id.clone()));

    // The icon finds the window, and is told what is looked at.
    let directory = harness.connector.runtime_dir.clone();
    let socket = Rc::new(WindowSocket::open(&directory, |_| {}).expect("the window listens"));
    let known_by = Rc::downgrade(&socket);
    harness.act(|window, w, _| window.is_known_by(known_by, w));
    let (sender, said) = std::sync::mpsc::channel();
    let path = window_sockets(&directory).remove(0);
    let (icon, greeting) = WindowLink::connect(
        &path,
        move |word| {
            let _ = sender.send(word);
        },
        || {},
    )
    .expect("the window is there");
    let looks_at = |session: Option<&SessionId>| WindowWord::LooksAt(session.cloned());
    let mut greeting = greeting.into_iter();
    assert!(matches!(
        greeting.next(),
        Some(WindowWord::ShowsQuestionsOf(_))
    ));
    assert_eq!(greeting.next(), Some(looks_at(Some(&second))));
    // What it says of questions has a test of its own.
    let looks = || loop {
        match said.recv_timeout(TIMEOUT).expect("the window says it") {
            WindowWord::ShowsQuestionsOf(_) => {}
            word => return word,
        }
    };

    // Another tab, then the settings over it, then the tab again.
    let shown = first.clone();
    harness.act(|window, w, cx| window.select(shown, w, cx));
    harness.draw();
    assert_eq!(looks(), looks_at(Some(&first)));
    harness.act(|window, w, cx| window.open_settings(w, cx));
    harness.draw();
    assert_eq!(looks(), looks_at(None));
    harness.press("escape");
    harness.draw();
    assert_eq!(looks(), looks_at(Some(&first)));

    // An agent waits elsewhere: the icon is there to say it.
    harness.report(&second, AgentEvent::new(AgentEventKind::Blocked));
    harness.wait_for_window("the agent waits", |window| {
        window.sessions[1].status == Status::Waiting
    });
    assert_eq!(harness.act_for(|window| window.notices.len()), 0);

    // The icon goes, and the window says it again, but for what is looked
    // at.
    drop(icon);
    let deadline = Instant::now() + TIMEOUT;
    while socket.leaves_to_the_icon(&second, &Subject::Status(1)) {
        assert!(Instant::now() < deadline, "the icon left");
        std::thread::yield_now();
    }
    harness.report(&first, AgentEvent::new(AgentEventKind::Blocked));
    harness.report(&second, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("the user is told by the window", |window| {
        window.sessions[1].status == Status::Done
    });
    let titles = harness.act_for(|window| {
        let titles = window.notices.iter().map(|notice| notice.title.clone());
        titles.collect::<Vec<_>>()
    });
    assert_eq!(titles, ["sh is done"]);
}

/// Asks something of the window, as the icon of the notification area does.
fn ask(harness: &mut Harness, request: WindowRequest) {
    harness
        .window
        .update(&mut harness.cx, |window, gpui_window, cx| {
            window.asked(request, gpui_window, cx);
        })
        .expect("window is open");
}

/// Runs git in `directory` without the configuration of whoever runs the
/// tests.
fn git(directory: &std::path::Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The line of a repository the daemon listed, in the list of the window.
fn repository(name: &str) -> Row {
    Row::Repository {
        name: name.to_owned(),
        listed: true,
    }
}

/// The line of a working tree in the list of the window: the one the
/// daemon listed at `listed`, and the last of its repository or not.
fn line(repository: &str, worktree: &str, listed: Option<usize>, last: bool) -> Row {
    Row::Worktree(Line {
        place: Place::new(repository, worktree),
        listed,
        last,
        merge: None,
    })
}

/// The name the window gives the line of a working tree.
fn place(repository: &str, worktree: &str) -> String {
    format!("place:{repository}/{worktree}")
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_task_is_asked_for_in_the_window_and_listed_under_its_worktree() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });

    // The daemon knows no repository: the prompt can only say so, and the
    // next key closes it without reaching the program.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt says there is no repository", |window| {
        window
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.repository().is_none())
    });
    harness.render("task_no_repository");
    harness.press("x");
    harness.wait_for_window("the prompt is closed", |window| window.prompt.is_none());

    // A repository with one commit, which the daemon is told about.
    let app = harness.connector.runtime_dir.path().join("app");
    std::fs::create_dir_all(&app).expect("create the repository");
    git(&app, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(app.join("README"), "one\n").expect("write a file");
    git(&app, &["add", "README"]);
    git(&app, &["commit", "--quiet", "--message", "first"]);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    client
        .add_repository(&app.to_string_lossy(), "")
        .expect("the repository is added");

    // A branch and a command are typed, and the task starts in a worktree
    // of its own.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is for the repository", |window| {
        window
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.repository())
            .is_some_and(|repository| repository.name == "app")
    });
    harness.render("task_empty");
    harness.press("f i x z backspace space p w d");
    harness.wait_for_window("what was typed is in the prompt", |window| {
        window
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.text() == "fix pwd")
    });
    harness.render("task_typed");
    harness.press("enter");
    harness.wait_for_window("the task is listed in its worktree", |window| {
        window.prompt.is_none()
            && window
                .sessions
                .iter()
                .any(|session| session.repository == "app" && session.worktree == "fix")
    });
    harness.wait_until("the program of the task, in its worktree", |snapshot| {
        snapshot.row_text(0).ends_with("/data/worktrees/app/fix")
    });
    harness.wait_for_window("the task is what is shown", |window| {
        window.selected() == Some(&window.sessions[1].id)
    });
    // The daemon said that its worktrees changed: the window asked for them.
    harness.wait_for_window("the worktrees are listed", |window| {
        window.worktrees.len() == 2
    });
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            repository("app"),
            // The main working tree has no session, and its line all the
            // same.
            line("app", "", Some(0), false),
            line("app", "fix", Some(1), true),
        ]
    );
    // The task is the one tab of its worktree, which is what is shown.
    harness.wait_for_window("the worktree of the task is shown", |window| {
        window.place == Place::new("app", "fix") && window.tabs().count() == 1
    });
    harness.render("task_listed");

    // Nothing of what was typed for the prompt went to the program that
    // was shown meanwhile. Going up the list passes the main working tree,
    // which has no tab to show.
    harness.press("ctrl-shift-pageup");
    harness.wait_for_window("the main working tree, which has no tab", |window| {
        window.place == Place::new("app", "") && window.selected().is_none()
    });
    harness.press("ctrl-shift-pageup");
    harness.wait_until("the first session again", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    assert_eq!(harness.screen().row_text(1), "");
    // Around the end of the list, the worktree again, and back.
    harness.press("ctrl-shift-pageup");
    harness.wait_for_window("the worktree of the task again", |window| {
        window.place == Place::new("app", "fix")
            && window.selected() == Some(&window.sessions[1].id)
    });
    harness.press("ctrl-shift-pagedown");
    harness.wait_until("the first session once more", |snapshot| {
        snapshot.row_text(0) == "one"
    });

    // A click beside the prompt while a task is asked for closes it:
    // the keys and what an input method writes go to one place, and what
    // was typed for the prompt is not for the program.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is open once more", |window| {
        window.prompt.is_some()
    });
    harness.press("a b");
    // Past the box of the prompt, which is over the middle of the window.
    harness.click(70, 3);
    harness.wait_for_window("a click beside the prompt closes it", |window| {
        window.prompt.is_none()
    });
    harness.press("z");
    harness.wait_until("what is typed is for the program again", |snapshot| {
        snapshot.row_text(0) == "onez"
    });

    // A branch that cannot be one: the reason is shown where the terminal
    // would be, and no session is left.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is open again", |window| window.prompt.is_some());
    harness.press(". . enter");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        let view = harness.view();
        let failure = harness
            .cx
            .update(|cx| view.read(cx).failure().map(str::to_owned));
        if let Some(reason) = failure {
            assert_eq!(reason, "\"..\" cannot be the name of a branch");
            break;
        }
        assert!(Instant::now() < deadline, "the refusal was never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_task_is_pasted_corrected_and_given_an_argument_with_blanks() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = harness.connector.runtime_dir.path().join("app");
    std::fs::create_dir_all(&app).expect("create the repository");
    git(&app, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(app.join("README"), "one\n").expect("write a file");
    git(&app, &["add", "README"]);
    git(&app, &["commit", "--quiet", "--message", "first"]);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    client
        .add_repository(&app.to_string_lossy(), "")
        .expect("the repository is added");

    harness.press("ctrl-shift-n");
    harness.wait_for_window("the prompt is open", |window| {
        window
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.repository().is_some())
    });
    let typed = |harness: &mut Harness| {
        harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                window.prompt.as_ref().map(|prompt| {
                    let (before, after) = prompt.around_cursor();
                    (
                        before.to_owned(),
                        after.to_owned(),
                        prompt.unfinished().is_some(),
                    )
                })
            })
            .expect("window is open")
    };
    let paste = |harness: &mut Harness, text: &str, keys: &'static str| {
        let text = text.to_owned();
        harness
            .cx
            .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
        harness.press(keys);
        harness.draw();
    };

    // A quote that is not closed: the prompt says so, and Enter starts
    // nothing.
    paste(&mut harness, "x sh \"open", "ctrl-v");
    assert_eq!(
        typed(&mut harness),
        Some(("x sh \"open".to_owned(), String::new(), true))
    );
    harness.render("task_unfinished");
    harness.press("enter");
    harness.draw();
    assert_eq!(
        typed(&mut harness),
        Some(("x sh \"open".to_owned(), String::new(), true))
    );

    // Start over. What is pasted is one line, whatever it was, and the
    // line is corrected where it is wrong: here its first letter is
    // missing.
    harness.press("ctrl-u");
    paste(
        &mut harness,
        "ix/quote sh -c 'printf \"%s|\" \"$@\"; cat'\n",
        "ctrl-shift-v",
    );
    paste(&mut harness, "sh \"two words\" three", "ctrl-v");
    harness.press("home f right");
    harness.draw();
    assert_eq!(
        typed(&mut harness),
        Some((
            "fi".to_owned(),
            "x/quote sh -c 'printf \"%s|\" \"$@\"; cat' sh \"two words\" three".to_owned(),
            false
        ))
    );
    harness.render("task_corrected");

    harness.press("enter");
    harness.wait_for_window("the task is listed in its worktree", |window| {
        window.prompt.is_none()
            && window
                .sessions
                .iter()
                .any(|session| session.repository == "app" && !session.worktree.is_empty())
    });
    // The program got its arguments as they were quoted.
    harness.wait_until("the program of the task prints its arguments", |snapshot| {
        snapshot.row_text(0) == "two words|three|"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn repositories_and_worktrees_are_managed_from_the_window() {
    let mut harness = Harness::start("printf one; cat");
    // Its worktrees are clicked on: they are seen without scrolling.
    harness.resize(900., 260.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let said = |window: &Workspace, what: &str, why: &str| {
        matches!(
            &window.said,
            Some(Said::Refusal { what: said, why: reason }) if said == what && reason.contains(why)
        )
    };

    // What is not in a repository is refused, and the reason is said until
    // a key is pressed. That key is not for the program.
    let base = harness.connector.runtime_dir.path().to_owned();
    let outside = base.join("outside");
    std::fs::create_dir_all(&outside).expect("create a directory");
    harness.act(|window, w, cx| window.add_repository(outside, w, cx));
    harness.wait_for_window("the refusal is said", |window| {
        said(
            window,
            "The repository was not added",
            "is not in a git repository",
        )
    });
    harness.render("repository_refused");
    harness.press("x");
    harness.wait_for_window("the refusal is closed", |window| window.said.is_none());
    assert_eq!(harness.screen().row_text(0), "one");
    assert_eq!(harness.rows(), [Row::Terminals]);

    // A repository with a worktree that was made behind the daemon. From
    // anywhere inside it: the folder that is chosen need not be its top.
    let app = base.join("app");
    std::fs::create_dir_all(app.join("src")).expect("create the repository");
    git(&app, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(app.join("README"), "one\n").expect("write a file");
    git(&app, &["add", "README"]);
    git(&app, &["commit", "--quiet", "--message", "first"]);
    let old = base.join("old");
    let path = old.to_string_lossy().into_owned();
    git(&app, &["worktree", "add", "--quiet", "-b", "old", &path]);
    let inside = app.join("src");
    harness.act(|window, w, cx| window.add_repository(inside, w, cx));
    harness.wait_for_window("the worktrees of the repository are listed", |window| {
        window.worktrees.len() == 2
    });
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            repository("app"),
            line("app", "", Some(0), false),
            line("app", "old", Some(1), true),
        ]
    );
    harness.render("worktrees_listed");

    // The menu of the repository offers a worktree, a task on a branch
    // that is asked for, and to forget it. The task is asked for in that
    // repository.
    let offered = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            menu::of_repository("app", false, true, None, Some(true), &window.agents)
        })
        .expect("window is open");
    let task = Action::NewTask {
        repository: "app".to_owned(),
    };
    assert_eq!(
        offered,
        [
            Action::NewWorktree {
                repository: "app".to_owned(),
                runs: Runs::Terminal,
            },
            task.clone(),
            Action::NewVersion {
                repository: "app".to_owned(),
            },
            Action::SetReview {
                repository: "app".to_owned(),
                on: false,
            },
            Action::SetLeaks {
                repository: "app".to_owned(),
                on: false,
            },
            Action::ForgetRepository {
                repository: "app".to_owned(),
            },
        ]
    );
    harness.right_click_on("repository:app");
    harness.wait_for_window("the menu of the repository is open", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == offered)
    });
    harness.render("repository_menu");
    harness.act(|window, w, cx| window.choose(task, w, cx));
    harness.wait_for_window("a task is asked for", |window| {
        window
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.repository())
            .is_some_and(|repository| repository.name == "app")
    });
    harness.press("escape");
    harness.wait_for_window("the prompt is closed", |window| window.prompt.is_none());

    // A click on the line of the worktree shows it. Nothing runs there:
    // it has no tab, and what is typed goes nowhere.
    harness.click_on(&place("app", "old"));
    harness.wait_for_window("the worktree is shown, without a tab", |window| {
        window.place == Place::new("app", "old")
            && window.selected().is_none()
            && window.shown_view().is_none()
    });
    harness.picture("worktree_without_tab");
    harness.press("x");
    // The `+` of its tabs opens a terminal there.
    harness.click_on("new-tab");
    harness.wait_for_window("the session is listed in its worktree", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    harness.wait_for_window("it is the one tab of its worktree", |window| {
        window.place == Place::new("app", "old") && window.tabs().count() == 1
    });
    let opened = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.sessions[1].clone())
        .expect("window is open");
    assert_eq!(
        (opened.repository.as_str(), opened.worktree.as_str()),
        ("app", "old")
    );
    assert_eq!(opened.cwd, path);
    // The list is of places: it has no line more.
    assert_eq!(harness.rows().len(), 5);
    // The first session, which is in no repository, got none of it.
    harness.click_on(TERMINALS);
    harness.wait_until("the first session again", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    assert_eq!(harness.screen().row_text(1), "");
    harness.click_on(&place("app", "old"));
    harness.wait_for_window("the worktree again, and its tab", |window| {
        window.place == Place::new("app", "old")
            && window.selected() == Some(&window.sessions[1].id)
    });

    // A removal is asked first, and a key that is not Enter keeps the
    // worktree.
    let remove = Action::RemoveWorktree {
        repository: "app".to_owned(),
        worktree: "old".to_owned(),
    };
    // Whether the work is merged is told while it is asked: nothing was
    // committed there yet.
    let ahead = |ending: &[SessionId], ahead| Said::Removal {
        repository: "app".to_owned(),
        worktree: "old".to_owned(),
        ending: ending.to_vec(),
        compared: Compared::Told(Comparison {
            branch: "old".to_owned(),
            base: "main".to_owned(),
            ahead,
            ..Comparison::default()
        }),
    };
    let removal = |ending: &[SessionId]| ahead(ending, 0);
    harness.act(|window, w, cx| window.choose(remove.clone(), w, cx));
    harness.wait_for_window("the removal is asked", |window| {
        window.said.as_ref() == Some(&removal(&[]))
    });
    harness.render("worktree_removal_asked");
    harness.press("x");
    harness.wait_for_window("the question is closed", |window| window.said.is_none());
    assert!(old.is_dir());

    // Something runs there: Enter does nothing until the box is ticked,
    // and it is still asked.
    harness.act(|window, w, cx| window.choose(remove.clone(), w, cx));
    harness.press("enter");
    harness.click_on("agree");
    harness.wait_for_window("it is still asked", |window| {
        window.said == Some(removal(&[])) && !window.can_agree()
    });
    // A click ticks it, and Space unticks it and ticks it again.
    let ending = std::slice::from_ref(&opened.id);
    harness.click_on("tick");
    harness.wait_for_window("the box is ticked", |window| {
        window.said == Some(removal(ending)) && window.can_agree()
    });
    harness.press("space");
    harness.act(|window, _, _| assert!(!window.can_agree()));
    // One that is started meanwhile was not agreed to.
    harness.press("space");
    harness.resize(900., 520.);
    harness.picture("worktree_removal_ticked");
    let socket = harness.connector.runtime_dir.daemon_socket();
    let other = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let late = other
        .create_session(CreateSession {
            cwd: path.clone(),
            ..session_to_create(&["cat".to_owned()])
        })
        .expect("the session starts");
    harness.wait_for_window("the box is to be ticked again", |window| {
        window.sessions.iter().any(|tab| tab.id == late.id)
            && window.said.is_some()
            && !window.can_agree()
    });

    // Work that is not committed keeps the worktree, and its tabs.
    std::fs::write(old.join("notes"), "two\n").expect("write a file");
    harness.press("space enter");
    harness.wait_for_window("the refusal is said", |window| {
        said(
            window,
            "app › old was not removed",
            "holds changes that are not committed",
        )
    });
    harness.press("enter");
    harness.wait_for_window("the refusal is closed", |window| window.said.is_none());
    harness.act(|window, _, _| assert_eq!(window.tabs().count(), 2));
    std::fs::remove_file(old.join("notes")).expect("remove the file");

    // It is removed with its tabs and leaves the list: the main working
    // tree of its repository is shown instead. Its branch stays, with the
    // commits that are not merged, which are said.
    for _ in 0..2 {
        git(
            &old,
            &["commit", "--quiet", "--allow-empty", "--message", "work"],
        );
    }
    harness.act(|window, w, cx| window.choose(remove.clone(), w, cx));
    harness.wait_for_window("what is not merged is said", |window| {
        window.said == Some(ahead(&[], 2))
    });
    harness.picture("worktree_removal_not_merged");
    harness.press("space enter");
    harness.wait_for_window("the worktree left the list", |window| {
        window.worktrees.len() == 1
            && window.sessions.len() == 1
            && window.place == Place::new("app", "")
    });
    assert!(!old.exists());
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            repository("app"),
            line("app", "", Some(0), true),
        ]
    );
    git(
        &app,
        &["rev-parse", "--verify", "--quiet", "refs/heads/old"],
    );

    // The main working tree of a repository is not one that is removed:
    // what is asked there is whether to forget the repository. A session
    // runs in it meanwhile.
    assert_eq!(
        harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                menu::of_worktree(&window.worktrees[0], &window.agents)
            })
            .expect("window is open"),
        [
            Action::NewTab {
                place: Place::new("app", ""),
                runs: Runs::Terminal,
            },
            Action::ShowChanges(Place::new("app", "")),
        ]
    );
    harness.act(|window, w, cx| window.open_tab(&Place::new("app", ""), &Runs::Terminal, w, cx));
    harness.wait_for_window("a session runs in the repository", |window| {
        window.sessions.len() == 2
    });
    let forget = Action::ForgetRepository {
        repository: "app".to_owned(),
    };
    let forgetting = Said::Forgetting {
        repository: "app".to_owned(),
    };
    harness.act(|window, w, cx| window.choose(forget.clone(), w, cx));
    harness.wait_for_window("forgetting is asked", |window| {
        window.said.as_ref() == Some(&forgetting)
    });
    harness.render("repository_forgetting_asked");
    harness.press("x");
    harness.wait_for_window("the question is closed", |window| window.said.is_none());
    harness.act(|window, w, cx| {
        window.worktrees.clear();
        window.list_worktrees(w, cx);
    });
    harness.wait_for_window("the daemon still knows the repository", |window| {
        window.worktrees.len() == 1
    });

    // Enter forgets it. Nothing is deleted, and what runs there goes on.
    harness.act(|window, w, cx| window.choose(forget.clone(), w, cx));
    harness.press("enter");
    harness.wait_for_window("the repository left the list", |window| {
        window.worktrees.is_empty()
    });
    assert!(app.join("README").is_file());
    // What runs there is all that tells of the place.
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            Row::Repository {
                name: "app".to_owned(),
                listed: false,
            },
            line("app", "", None, true),
        ]
    );
    harness.press("y");
    harness.wait_until("the session in the repository still answers", |snapshot| {
        snapshot.text().contains('y')
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_daemon_of_another_build_is_said_and_restarted_from_the_window() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    // A window that has no program to compare the daemon with says nothing.
    harness.wait_for_window("nothing is said", |window| {
        window.daemon == DaemonBuild::Same
    });

    // The program that goes with the window. The daemon that runs did not
    // say which build it is, as one from before builds were told: it is
    // another build.
    let program = harness.connector.runtime_dir.path().join("gypaete");
    std::fs::write(&program, "one build").expect("write the program");
    harness.connector.daemon_program = Some(program.clone());
    harness.reopen_window();
    harness.wait_for_window("the other build is said", |window| {
        window.daemon == DaemonBuild::Other
    });
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.render("daemon_of_another_build");

    // Restarted from the window: the daemon stops as its process would,
    // once it is asked to.
    let daemon = harness.daemon.take().expect("a daemon runs");
    let serving = std::thread::spawn(move || daemon.wait());
    harness.act(|window, w, cx| window.restart_daemon(w, cx));
    // The window of a test starts no daemon: it finds none, and says so.
    // The session is still shown as it was.
    harness.wait_for_window("the window knows it is disconnected", |window| {
        window.disconnected().is_some() && window.daemon == DaemonBuild::Same
    });
    serving.join().expect("the daemon stopped");
    assert_eq!(harness.screen().row_text(0), "one");

    // The next daemon is the build of the program of the window: it has
    // the session, and there is nothing to say.
    harness.start_daemon();
    harness.press("y");
    harness.wait_for_window("the window is connected again", |window| {
        window.disconnected().is_none() && window.sessions.len() == 1
    });
    harness.wait_for_window("nothing is said", |window| {
        window.daemon == DaemonBuild::Same
    });
    harness.press("o k enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(1) == "ok"
    });

    // The program is built again while that daemon runs: a window opened
    // then finds a daemon of the build before.
    std::fs::write(&program, "another build").expect("write the program");
    harness.reopen_window();
    harness.wait_for_window("the other build is said", |window| {
        window.daemon == DaemonBuild::Other
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_opens_on_the_session_it_was_asked_for() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let mut first = None;
    harness.act(|window, _, _| first = window.selected().cloned());
    let first = first.expect("a session is shown");
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });

    // Without a word, the most recent one.
    harness.reopen_window();
    harness.wait_until("the most recent session", |snapshot| {
        snapshot.row_text(0) == "two"
    });

    harness.reopen_window_with(&Options {
        session: Some(first.to_string()),
        ..Options::default()
    });
    harness.wait_until("the session that was asked for", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.act(|window, _, _| assert_eq!(window.selected(), Some(&first)));

    // One that does not exist is not a reason to show nothing.
    harness.reopen_window_with(&Options {
        session: Some("no-such-session".to_owned()),
        ..Options::default()
    });
    harness.wait_until("the most recent session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_closes_when_everything_is_asked_to_end() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");

    // Asked by another client, as the icon of the notification area does.
    let socket = harness.connector.runtime_dir.daemon_socket();
    let other = gypaete_client::Client::connect(&socket, "test icon", |_| {})
        .expect("connect to the daemon");
    let asking = std::thread::spawn(move || other.quit());
    harness.wait_for_window("the window is on its way out", |window| window.quitting);
    asking
        .join()
        .expect("the other client ended")
        .expect("everything ended");

    // The daemon hangs up when it stops. The window does not look for the
    // next one, which it would otherwise start.
    harness.stop_daemon();
    harness.wait_for_window("the window was hung up on", |window| !window.is_connected());
    harness.act(|window, _, _| {
        assert!(window.quitting);
        assert!(!window.is_reconnecting());
        assert_eq!(window.disconnected(), None);
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_stopped_session_is_started_again_by_a_click_or_by_enter() {
    let mut harness = Harness::start(r"printf 'started\r\n'; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "started");
    harness.press("h i enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(2) == "hi"
    });
    let mut shown = None;
    harness.act(|window, _, _| shown = window.selected().cloned());
    let session = shown.expect("a session is shown");
    harness.run_programs_again_without_asking();

    // Everything stops under the window: its session is still listed,
    // stopped, and the terminal it showed is no longer there.
    harness.stop_everything();
    harness.wait_for_window("the session is stopped", |window| {
        window.sessions.len() == 1 && window.sessions[0].stopped && window.shown_view().is_none()
    });

    // Gypaete is opened again: the session is there, and nothing runs.
    harness.start_daemon();
    harness.reopen_window();
    harness.wait_for_window("the stopped session is listed", |window| {
        window.sessions.len() == 1 && window.sessions[0].stopped
    });
    harness.act(|window, _, cx| {
        assert_eq!(window.selected(), Some(&session));
        assert!(window.shown_view().is_none());
        assert_eq!(window.stopped_shown(cx), Some(session.clone()));
    });
    harness.picture("stopped_session");
    // Going through the tabs or the places with the keyboard starts
    // nothing, and neither does a click on the line of its place.
    harness.press("ctrl-tab ctrl-shift-pagedown");
    harness.click_on(TERMINALS);
    harness.draw();
    harness.act(|window, _, _| {
        assert!(window.sessions[0].stopped);
        assert!(window.shown_view().is_none());
    });

    // A click on its tab starts it: the terminal shows what it showed,
    // and the program runs below.
    let tab = harness.tab(0);
    harness.click_on(&tab);
    harness.wait_until("what the terminal showed, then the program", |snapshot| {
        snapshot.row_text(3) == "started"
    });
    let screen = harness.screen();
    assert_eq!(screen.row_text(0), "started");
    assert_eq!(screen.row_text(1), "hi");
    assert_eq!(screen.row_text(2), "hi");
    harness.wait_for_window("the session runs", |window| !window.sessions[0].stopped);
    harness.act(|window, _, cx| assert_eq!(window.stopped_shown(cx), None));
    // It has the keys, as any session that is shown.
    harness.press("o k enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(5) == "ok"
    });
    // A second click on a session that runs starts nothing more.
    harness.click_on(&tab);
    harness.draw();
    assert_eq!(harness.screen().row_text(6), "");

    // Once more, with Enter where its terminal would be.
    harness.stop_everything();
    harness.start_daemon();
    harness.reopen_window();
    harness.wait_for_window("the stopped session is listed", |window| {
        window.sessions.len() == 1 && window.sessions[0].stopped
    });
    harness.press("enter");
    harness.wait_until("the program, a third time", |snapshot| {
        let text = snapshot.text();
        let last = text.lines().rfind(|line| !line.is_empty());
        last == Some("started")
    });
    harness.wait_for_window("the session runs", |window| !window.sessions[0].stopped);
    // Enter is then a key like another, for the program. The window is
    // small: what was shown first has gone up into the history by now.
    harness.press("y enter");
    harness.wait_until("the program answers", |snapshot| {
        let text = snapshot.text();
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        lines.ends_with(&["ok", "ok", "started", "y", "y"])
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_stopped_session_that_cannot_be_started_says_why_and_is_closed_from_its_menu() {
    // Without a `gypaete` to ask whether its program is to run again.
    let mut harness = Harness::start(r"printf 'started\r\n'; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "started");
    harness.stop_everything();
    harness.connector.daemon_program = Some("/nowhere/gypaete".into());
    harness.start_daemon();
    harness.reopen_window();
    harness.wait_for_window("the stopped session is listed", |window| {
        window.sessions.len() == 1 && window.sessions[0].stopped
    });

    let tab = harness.tab(0);
    harness.click_on(&tab);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        let view = harness.view();
        let failure = harness
            .cx
            .update(|cx| view.read(cx).failure().map(str::to_owned));
        if let Some(reason) = failure {
            assert!(reason.contains("gypaete"), "{reason}");
            break;
        }
        assert!(Instant::now() < deadline, "the failure was never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
    // It is still stopped, and can be tried again.
    harness.act(|window, _, cx| {
        assert!(window.sessions[0].stopped);
        assert!(window.stopped_shown(cx).is_some());
    });

    // Closing it asks first, and says what closing does to it.
    let session = harness.window.update(&mut harness.cx, |window, _, _| {
        window.sessions[0].id.clone()
    });
    let session = session.expect("window is open");
    harness.right_click_on(&tab);
    harness.act(|window, window_handle, cx| {
        window.choose(Action::CloseSession(session.clone()), window_handle, cx);
    });
    harness.draw();
    harness.act(|window, _, _| {
        assert_eq!(window.said, Some(Said::Closing(session.clone())));
    });
    harness.picture("closing_a_stopped_session");
    harness.press("enter");
    harness.wait_for_window("the session is forgotten", |window| {
        window.sessions.is_empty()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_whose_build_was_replaced_says_so() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    replace_the_build_of_the_window(&mut harness, None);

    // It is this window that is out of date: it says so, and does not
    // offer to bring back the daemon that was replaced. Nothing is where it
    // was started from to open in its place.
    harness.wait_for_window("the window says it was replaced", |window| {
        window.daemon == DaemonBuild::Successor && window.sessions.len() == 1
    });
    harness.act(|window, _, _| assert!(!window.reopened));
    assert_eq!(harness.screen().row_text(0), "one");
    harness.render("window_of_a_replaced_build");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_whose_build_was_replaced_opens_the_next_one() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.press("ctrl-shift-tab");
    harness.wait_until("the first session again", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let mut shown = None;
    harness.act(|window, _, _| shown = window.selected().cloned());

    // Another build is where the window was started from: it is asked to
    // open, on the session the window shows, and says that it did.
    let asked = Arc::new(Mutex::new(Vec::new()));
    let reopen = {
        let asked = Arc::clone(&asked);
        Reopen::new(move |session| {
            asked.lock().expect("lock").push(session.cloned());
            true
        })
    };
    replace_the_build_of_the_window(&mut harness, Some(reopen));
    harness.wait_for_window("the window opened the next one", |window| window.reopened);
    assert!(shown.is_some());
    assert_eq!(*asked.lock().expect("lock"), [shown]);
}

/// Gives the window of `harness` a program and a daemon of that build, then
/// has a daemon of another build take the place of that one, as "Restart
/// the daemon" does in a window of the other build. Returns once the window
/// is connected to it, or was hung up on and asked to look again.
fn replace_the_build_of_the_window(harness: &mut Harness, reopen: Option<Reopen>) {
    // The program that goes with the window, and a daemon of that build.
    let directory = harness.connector.runtime_dir.path().to_owned();
    let program = directory.join("gypaete");
    std::fs::write(&program, "one build").expect("write the program");
    harness.connector.daemon_program = Some(program);
    harness.connector.reopen = reopen;
    let mut shown = None;
    harness.act(|window, _, _| shown = window.selected().map(ToString::to_string));
    harness.stop_daemon();
    harness.start_daemon();
    // On the session that was shown: `--session` says which.
    harness.reopen_window_with(&Options {
        session: shown,
        ..Options::default()
    });
    harness.wait_for_window("nothing is said of the daemon", |window| {
        window.daemon == DaemonBuild::Same && !window.sessions.is_empty()
    });
    // The host of the session told no build, as one from before hosts told
    // theirs: the list says that it is another build than the daemon.
    harness.wait_for_window("the host is said to be another build", |window| {
        window.sessions[0].host_is_another_build
    });
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.render("host_of_another_build");

    // Another build of the program, installed elsewhere, takes the place
    // of the daemon: what "Restart the daemon" does in a window of that
    // build.
    let newer = directory.join("newer").join("gypaete");
    std::fs::create_dir_all(newer.parent().expect("a directory")).expect("create");
    std::fs::write(&newer, "another build").expect("write the program");
    let daemon = harness.daemon.take().expect("a daemon runs");
    let serving = std::thread::spawn(move || daemon.wait());
    let of_the_newer = Connector {
        daemon_program: Some(newer),
        ..harness.connector.clone()
    };
    harness.daemon =
        Some(Daemon::replace(daemon_config(&of_the_newer)).expect("the daemon is replaced"));
    serving.join().expect("the first daemon stopped");

    // The window was hung up on. The window of a test starts no daemon
    // and waits for none: it can have looked for the next one before it
    // was there, and then looks again when asked to.
    harness.wait_for_window("the window noticed", |window| {
        window.disconnected().is_some() || window.daemon == DaemonBuild::Successor
    });
    // Asked to open again only once it knows that it was replaced.
    let mut lost = false;
    harness.act(|window, _, _| lost = window.disconnected().is_some());
    if lost {
        harness.press("y");
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_with_room_says_how_many_agents_wait_and_leads_to_them() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    for name in ["two", "three", "four"] {
        harness.start_session(&format!("printf {name}; cat"));
        harness.wait_until("the next session", |snapshot| snapshot.row_text(0) == name);
    }
    harness.wait_for_window("the sessions are listed", |window| {
        window.sessions.len() == 4
    });
    harness.resize(1240., 660.);
    let sessions: Vec<SessionId> = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window
                .sessions
                .iter()
                .map(|session| session.id.clone())
                .collect()
        })
        .expect("window is open");
    for (session, kind, detail) in [
        (
            0,
            AgentEventKind::Blocked,
            "Bash: Run the tests of the workspace",
        ),
        (
            1,
            AgentEventKind::Blocked,
            "Edit crates/gypaete-term/src/color.rs",
        ),
        (2, AgentEventKind::TurnEnded, "All tests pass."),
        (3, AgentEventKind::TurnStarted, ""),
    ] {
        harness.report(
            &sessions[session],
            AgentEvent::new(AgentEventKind::TurnStarted),
        );
        harness.report(&sessions[session], AgentEvent::new(kind).detail(detail));
    }
    harness.wait_for_window("two agents wait", |window| {
        let count = |status| {
            let has = |session: &&gypaete_client::SessionInfo| session.status == status;
            window.sessions.iter().filter(has).count()
        };
        (
            count(Status::Waiting),
            count(Status::Done),
            count(Status::Working),
        ) == (2, 1, 1)
    });
    harness.wait_for_marble();
    harness.render("window_light");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_for_marble();
    harness.wait_until("the terminal turns dark", |snapshot| {
        snapshot.background == Theme::Dark.palette().background
    });
    harness.render("window_dark");

    // How many wait unfolds them, and each leads to its terminal.
    for waiting in [0, 1, 0] {
        harness.click_on("waiting");
        harness.click_on(&format!("blocked:{}", sessions[waiting]));
        harness.wait_for_window("an agent that waits is shown", |window| {
            window.selected() == Some(&window.sessions[waiting].id) && !window.is_overview_open()
        });
    }
    harness.press("ctrl-shift-w");
    harness.wait_for_window("closing it is asked", |window| window.said.is_some());
    harness.render("window_asks");

    // The buttons do what the keys do.
    harness.click_on("refuse");
    harness.wait_for_window("it is kept", |window| {
        window.said.is_none() && window.sessions.len() == 4
    });
    harness.press("ctrl-shift-w");
    harness.wait_for_window("closing it is asked again", |window| window.said.is_some());
    harness.click_on("agree");
    harness.wait_for_window("it is closed", |window| window.sessions.len() == 3);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_theme_changes_for_the_window_and_for_the_programs_that_run() {
    let mut harness = Harness::start(r"printf '\033[31mred\033[0m plain'; read -r _");
    harness.wait_until("the session", |snapshot| {
        snapshot.row_text(0) == "red plain"
    });
    harness.resize(1240., 760.);
    let shows = |theme: Theme| {
        let palette = theme.palette();
        move |snapshot: &Snapshot| {
            snapshot.background == palette.background && snapshot.row(0)[0].fg == palette.ansi[1]
        }
    };
    // Light from the first screen, though nobody chose it.
    harness.wait_until("the light theme", shows(Theme::Light));
    let light = harness.render("theme_light");
    assert!(light.cell_is(40, 5, Theme::Light.palette().background));

    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_until("the terminal turns dark", shows(Theme::Dark));
    let dark = harness.render("theme_dark");
    assert!(dark.cell_is(40, 5, Theme::Dark.palette().background));

    // A session that is started now is dark from its first screen.
    harness.start_session("printf '\\033[31mnew'; read -r _");
    harness.wait_until("the new session", |snapshot| snapshot.row_text(0) == "new");
    assert!(shows(Theme::Dark)(&harness.screen()));

    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_until("light again", shows(Theme::Light));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_marble_stays_where_it_is_when_the_window_grows() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.press("ctrl-shift-w enter");
    harness.wait_for_window("the session is closed", |window| window.sessions.is_empty());

    // Nothing but marble below what is written, on both surfaces.
    harness.resize(1100., 700.);
    harness.wait_for_marble();
    let before = harness.picture("marble_before");
    harness.resize(1500., 1000.);
    harness.wait_for_marble();
    let after = harness.picture("marble_after");
    // The list is as wide in both, and above its footer nothing moved.
    let scale = before.width() / 1100;
    let mut colors = std::collections::HashSet::new();
    for y in (300..600).step_by(7) {
        for x in (4..280).step_by(7) {
            let (x, y) = (x * scale, y * scale);
            assert_eq!(before.get_pixel(x, y), after.get_pixel(x, y), "at {x}, {y}");
            colors.insert(before.get_pixel(x, y).0);
        }
    }
    assert!(colors.len() > 20, "a stone is not of one color");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_folder_with_a_name_no_repository_can_have_is_added_from_the_window() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });

    // The window cannot give a name: the daemon makes one from the folder.
    let hidden = harness.connector.runtime_dir.path().join(".nixos-config");
    std::fs::create_dir_all(&hidden).expect("create the repository");
    git(&hidden, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(hidden.join("README"), "one\n").expect("write a file");
    git(&hidden, &["add", "README"]);
    git(&hidden, &["commit", "--quiet", "--message", "first"]);
    harness.act(|window, w, cx| window.add_repository(hidden, w, cx));
    harness.wait_for_window("the repository is listed", |window| {
        window.worktrees.len() == 1
    });
    harness.wait_for_window("nothing is refused", |window| window.said.is_none());
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            repository("nixos-config"),
            line("nixos-config", "", Some(0), true),
        ]
    );
}

/// Makes a repository with one commit in the directory of a test, and has
/// the window add it.
fn add_a_repository(harness: &mut Harness, name: &str) -> std::path::PathBuf {
    let directory = harness.connector.runtime_dir.path().join(name);
    std::fs::create_dir_all(&directory).expect("create the repository");
    git(&directory, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(directory.join("README"), "one\n").expect("write a file");
    git(&directory, &["add", "README"]);
    git(&directory, &["commit", "--quiet", "--message", "first"]);
    let added = directory.clone();
    harness.act(|window, w, cx| window.add_repository(added, w, cx));
    harness.wait_for_window("the repository is listed", |window| {
        window
            .worktrees
            .iter()
            .any(|worktree| worktree.repository == name)
    });
    directory
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_that_takes_a_while_is_said_to_be_made() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    harness.resize(900., 520.);
    harness.click_on("new-worktree:app");
    harness.agree_to_the_name();
    let is_said = |harness: &mut Harness| {
        harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                window.drawn.at("making-a-worktree").is_some()
            })
            .expect("window is open")
    };
    // What git does is done away from the UI thread, which here is when
    // this test lets it: the window is drawn meanwhile.
    let deadline = Instant::now() + TIMEOUT;
    while !is_said(&mut harness) {
        assert!(Instant::now() < deadline, "it is never said");
        std::thread::sleep(Duration::from_millis(50));
        harness.draw_meanwhile();
    }
    harness.act(|window, _, _| assert!(window.is_turning()));
    harness.picture("worktree_being_made");

    harness.wait_for_window("the worktree is there", |window| {
        window.worktrees.len() == 2 && window.selected().is_some()
    });
    harness.draw();
    assert!(!is_said(&mut harness));
    harness.act(|window, _, _| assert!(!window.is_turning()));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_proposes_is_started_by_a_click() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    // Before anything can be started: it stands for the real one.
    harness.install_agent("claude");
    add_a_repository(&mut harness, "app");
    harness.click_on("new-worktree:app");
    harness.agree_to_the_name();
    harness.wait_for_window("the worktree is there", |window| {
        window.selected().is_some() && window.place.is_attached()
    });
    let here = harness.act_for(|window| (window.place.clone(), window.selected().cloned()));
    let session = here.1.clone().expect("a session is shown");

    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let propose = |name: &str| {
        let proposal = Proposal {
            name: name.to_owned(),
            summary: "Animate the bones of what is merged".to_owned(),
            message: "The user wants an animation when a worktree is merged.\n\nPropose \
                      drawings first, then wait for an answer.\nIt has to be possible to turn it \
                      off, in the settings of the window."
                .to_owned(),
            agent: "claude".to_owned(),
            model: "opus".to_owned(),
            effort: "high".to_owned(),
            ..Proposal::default()
        };
        client.propose(&session, proposal).expect("it is proposed");
    };
    let proposed = |window: &Workspace, count: usize| {
        window
            .sessions
            .iter()
            .map(|session| session.proposals.len())
            .sum::<usize>()
            == count
    };
    propose("falling-bones");
    harness.wait_for_window("it is proposed", |window| proposed(window, 1));
    harness.picture("proposal");
    harness.click_on("message-of-proposal");
    harness.draw();
    harness.picture("proposal_with_its_message");

    // No key starts it: it is for the terminal.
    harness.press("enter");
    harness.act(|window, _, _| assert!(proposed(window, 1)));

    // What it runs with can be changed: the menu stays while it is.
    let is_open = |harness: &mut Harness| {
        harness.draw();
        harness.act_for(|window| window.drawn.at("choose-Effort:low").is_some())
    };
    harness.click_on("change-proposal");
    assert!(is_open(&mut harness));
    harness.picture("proposal_choice");
    harness.click_on("choose-Model:Haiku");
    harness.click_on("choose-Effort:low");
    assert!(is_open(&mut harness));
    harness.picture("proposal_changed");
    harness.click_on("choose-proposed");
    harness.draw();
    assert!(harness.act_for(|window| window.drawn.at("choose-proposed").is_none()));
    harness.click_on("choose-Model:Haiku");
    // The arrow closes it, and opens it again. So does any key close it.
    harness.click_on("change-proposal");
    assert!(!is_open(&mut harness));
    harness.click_on("change-proposal");
    assert!(is_open(&mut harness));
    harness.press("escape");
    assert!(!is_open(&mut harness));

    harness.click_on("start-proposal");
    harness.wait_for_window("it is started", |window| {
        proposed(window, 0)
            && window
                .sessions
                .iter()
                .any(|session| session.worktree == "falling-bones")
    });
    let args = harness.act_for(|window| {
        let mut tabs = window.sessions.iter();
        let started = tabs.find(|tab| tab.worktree == "falling-bones");
        started.map(|tab| tab.args[..5].to_vec())
    });
    assert_eq!(
        args.expect("it is there"),
        ["--model", "haiku", "--effort", "high", "--"]
    );
    // What was looked at still is.
    let now = harness.act_for(|window| (window.place.clone(), window.selected().cloned()));
    assert_eq!(now, here);

    // From another place, its line tells of it.
    propose("another");
    harness.wait_for_window("it is proposed", |window| proposed(window, 1));
    harness.click_on(TERMINALS);
    harness.draw();
    harness.picture("proposal_elsewhere");
    let is_shown =
        |harness: &mut Harness| harness.act_for(|w| w.drawn.at("dismiss-proposal").is_some());
    assert!(!is_shown(&mut harness));
    harness.click_on(&place("app", &here.0.worktree));
    harness.draw();
    assert!(is_shown(&mut harness));
    // Why it is dismissed is written in its box, which takes the keys once
    // it is clicked, and Enter dismisses it.
    harness.click_on("reason-of-proposal");
    review::type_words(&mut harness, "Done here already");
    harness.picture("proposal_reason");
    harness.act(|window, _, cx| {
        let written: Vec<&str> = window
            .reasons
            .values()
            .map(|reason| reason.written(cx))
            .collect();
        assert_eq!(written, ["Done here already"]);
    });
    harness.press("enter");
    harness.wait_for_window("it is gone", |window| {
        proposed(window, 0) && window.reasons.is_empty()
    });
    // Without one, Dismiss is all it takes.
    propose("a-third");
    harness.wait_for_window("it is proposed", |window| proposed(window, 1));
    harness.click_on("dismiss-proposal");
    harness.wait_for_window("it is gone", |window| proposed(window, 0));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_proposes_is_in_its_own_terminal() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    harness.click_on("new-worktree:app");
    harness.agree_to_the_name();
    harness.wait_for_window("the worktree is there", |window| {
        window.selected().is_some() && window.place.is_attached()
    });
    let agent = harness.act_for(|window| window.selected().cloned().expect("it is shown"));
    harness.click_on("new-tab");
    harness.wait_for_window("a terminal beside it", |window| {
        window.tabs().count() == 2 && window.selected().is_some_and(|shown| *shown != agent)
    });
    let terminal = harness.act_for(|window| window.selected().cloned().expect("it is shown"));
    harness.drag_tab(&agent, "shown", (0.05, 0.5));
    harness.wait_for_window("they share the screen", |window| {
        let panes: Vec<&SessionId> = window.panes().iter().map(|pane| &pane.id).collect();
        panes == [&agent, &terminal]
    });
    let rows = |harness: &mut Harness, id: &SessionId| {
        harness.act_for(|window| {
            window
                .sessions
                .iter()
                .find(|tab| tab.id == *id)
                .map(|tab| tab.size.rows)
        })
    };
    let pane = |id: &SessionId| format!("pane:{id}");
    let box_of = |id: &SessionId| format!("proposals-of:{id}");
    let is_drawn = |harness: &mut Harness, name: &str| {
        harness.draw();
        harness.act_for(|window| window.drawn.at(name).is_some())
    };
    // As the daemon has them, once the terminals have told it.
    harness.wait_for_sizes();
    let (agent_rows, terminal_rows) = (rows(&mut harness, &agent), rows(&mut harness, &terminal));

    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let propose = |name: &str| {
        let proposal = Proposal {
            name: name.to_owned(),
            summary: "Animate the bones of what is merged".to_owned(),
            message: "The user wants an animation when a worktree is merged.".to_owned(),
            agent: "claude".to_owned(),
            model: "opus".to_owned(),
            effort: "high".to_owned(),
            ..Proposal::default()
        };
        client.propose(&agent, proposal).expect("it is proposed");
    };
    let proposed = |window: &Workspace, count: usize| {
        let tab = window.sessions.iter().find(|tab| tab.id == agent);
        tab.map(|tab| tab.proposals.len()) == Some(count)
    };
    propose("falling-bones");
    harness.wait_for_window("it is proposed", |window| proposed(window, 1));

    // It is at the top of the terminal of its agent, under its bar, as wide
    // as it, and nowhere else.
    let (tile, there) = (harness.part(&pane(&agent)), harness.part(&box_of(&agent)));
    let bar = harness.part(&format!("bar:{agent}"));
    assert!(
        (tile.left() - there.left()).abs() <= px(1.)
            && (tile.size.width - there.size.width).abs() <= px(1.)
            && (bar.bottom() - there.top()).abs() <= px(1.),
        "{there:?} in {tile:?}"
    );
    let start = harness.part("start-proposal");
    assert!(tile.contains(&start.center()), "{start:?} in {tile:?}");
    assert!(!is_drawn(&mut harness, &box_of(&terminal)));
    assert!(!is_drawn(&mut harness, "proposals"));
    harness.picture("proposal_in_its_tile");
    // Ctrl+Shift and an arrow select a word in its box there, and do not
    // give the keys to the other terminal of the page.
    harness.click_on("reason-of-proposal");
    let shown = harness.act_for(|window| window.selected().cloned());
    review::type_words(&mut harness, "Done here already");
    harness.press("ctrl-shift-left");
    review::type_words(&mut harness, "now");
    harness.act(|window, _, cx| {
        let written: Vec<&str> = window
            .reasons
            .values()
            .map(|reason| reason.written(cx))
            .collect();
        assert_eq!(written, ["Done here now"]);
        assert_eq!(window.selected().cloned(), shown);
    });
    // Its terminal has fewer rows, the other one all it had.
    harness.wait_for_window("only its terminal is lower", |window| {
        let rows = |id: &SessionId| {
            let tab = window.sessions.iter().find(|tab| tab.id == *id);
            tab.map(|tab| tab.size.rows)
        };
        rows(&agent) < agent_rows && rows(&terminal) == terminal_rows
    });

    // Narrow, what answers it goes under what it is about, and stays in
    // its terminal.
    let divider = harness.middle_of_part("divider:[]:1");
    let to = point(tile.left() + px(300.), divider.y);
    harness.hold(divider, to);
    harness.release_button_at(to);
    let tile = harness.part(&pane(&agent));
    assert!(tile.size.width < px(320.), "{tile:?}");
    for name in [
        "start-proposal",
        "change-proposal",
        "reason-of-proposal",
        "dismiss-proposal",
    ] {
        let part = harness.part(name);
        assert!(
            part.left() >= tile.left() - px(1.) && part.right() <= tile.right() + px(1.),
            "{name} {part:?} out of {tile:?}"
        );
    }
    harness.picture("proposal_in_a_narrow_tile");

    // Several are one under the other there, with half of it at most.
    propose("rising-bones");
    harness.wait_for_window("both are proposed", |window| proposed(window, 2));
    harness.resize(1100., 420.);
    let (tile, there) = (harness.part(&pane(&agent)), harness.part(&box_of(&agent)));
    assert!(
        there.size.height <= tile.size.height / 2. + px(1.),
        "{there:?} in {tile:?}"
    );

    // Where its terminal is not on the screen, its tab says it, and it is
    // not shown over another one. A new tab is a page of its own.
    harness.click_on("new-tab");
    harness.wait_for_window("a third one on a page of its own", |window| {
        window.tabs().count() == 3
            && window.panes().is_empty()
            && window
                .selected()
                .is_some_and(|shown| *shown != agent && *shown != terminal)
    });
    assert!(is_drawn(&mut harness, &format!("proposes:{agent}")));
    assert!(!is_drawn(&mut harness, &box_of(&agent)));
    assert!(!is_drawn(&mut harness, "start-proposal"));
    harness.picture("proposal_off_the_screen");
    harness.click_on(&format!("tab:{agent}"));
    harness.wait_for_window("the two again", |window| window.selected() == Some(&agent));
    assert!(is_drawn(&mut harness, &box_of(&agent)));
    assert!(!is_drawn(&mut harness, &format!("proposes:{agent}")));
}
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_a_closed_session_proposed_waits_in_the_main_working_tree() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    add_a_repository(&mut harness, "app");
    harness.click_on("new-worktree:app");
    harness.agree_to_the_name();
    harness.wait_for_window("the worktree is there", |window| {
        window.selected().is_some() && window.place.is_attached()
    });
    let (here, session) =
        harness.act_for(|window| (window.place.clone(), window.selected().cloned()));
    let session = session.expect("a session is shown");

    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let proposal = Proposal {
        name: "round-tray".to_owned(),
        summary: "Make the tray icon round".to_owned(),
        message: "The user wants the icon of the tray round.".to_owned(),
        agent: "claude".to_owned(),
        model: "opus".to_owned(),
        effort: "high".to_owned(),
        ..Proposal::default()
    };
    client.propose(&session, proposal).expect("it is proposed");
    harness.wait_for_window("it is proposed", |window| {
        window.sessions.iter().any(|tab| !tab.proposals.is_empty())
    });
    client.close_session(&session).expect("it is closed");
    let main = Place::new("app", "");
    harness.wait_for_window("it waits in the main working tree", |window| {
        let left = window.left_proposals(&main);
        left.len() == 1 && left[0].from_worktree == here.worktree
    });
    // Its line says so, and it is shown there.
    harness.click_on(&place("app", ""));
    harness.draw();
    harness.picture("proposal_left");
    harness.click_on("start-proposal");
    harness.wait_for_window("it is started", |window| {
        window.left_proposals(&main).is_empty()
            && window
                .sessions
                .iter()
                .any(|session| session.worktree == "round-tray")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_second_agent_in_a_folder_is_said_and_nothing_is_prevented() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let terminal = harness.act_for(|window| window.selected().cloned().expect("it is shown"));
    let program = harness.connector.runtime_dir.path().join("agents/claude");
    let program = program.to_string_lossy().into_owned();
    let open = |harness: &mut Harness| {
        let count = harness.act_for(|window| window.sessions.len());
        let create = session_to_create(std::slice::from_ref(&program));
        harness.act(|window, w, cx| window.start(create, None, w, cx));
        harness.wait_for_window("the agent is there", |window| {
            window.sessions.len() == count + 1 && window.selected().is_some()
        });
        harness.wait_until("it runs", |snapshot| {
            snapshot.row_text(0).starts_with("agent claude")
        });
        harness.act_for(|window| window.selected().cloned().expect("it is shown"))
    };
    let is_said = |harness: &mut Harness| {
        harness.draw();
        harness.act_for(|window| window.drawn.at("dismiss-company").is_some())
    };

    // With a terminal, an agent is alone.
    let first = open(&mut harness);
    assert!(!is_said(&mut harness));

    // The second one is started, and has the keys.
    let second = open(&mut harness);
    assert!(is_said(&mut harness));
    harness.picture("company");
    harness.press("h i enter");
    harness.wait_until("what is typed reaches it", |snapshot| {
        (0..4).any(|row| snapshot.row_text(row) == "hi")
    });
    assert!(is_said(&mut harness));

    // It is said with the other one too, and not with the terminal.
    harness.click_on(&format!("tab:{first}"));
    assert!(is_said(&mut harness));
    harness.click_on(&format!("tab:{terminal}"));
    assert!(!is_said(&mut harness));

    // Put away, it is with both, until another one is opened.
    harness.click_on(&format!("tab:{second}"));
    harness.click_on("dismiss-company");
    assert!(!is_said(&mut harness));
    harness.click_on(&format!("tab:{first}"));
    assert!(!is_said(&mut harness));
    let third = open(&mut harness);
    assert!(is_said(&mut harness));

    // Those that are left are known.
    let client = Client::connect(
        &harness.connector.runtime_dir.daemon_socket(),
        "test",
        |_| {},
    )
    .expect("connect to the daemon");
    client.close_session(&third).expect("it is closed");
    harness.wait_for_window("it is gone", |window| window.sessions.len() == 3);
    harness.click_on(&format!("tab:{second}"));
    assert!(!is_said(&mut harness));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_handed_over_is_shown_on_both_sides_and_can_be_withdrawn() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    add_a_repository(&mut harness, "app");
    let mut worktrees = Vec::new();
    for count in 1..=2 {
        harness.click_on("new-worktree:app");
        let name = harness.agree_to_the_name();
        harness.wait_for_window("the worktree is there", |window| {
            window.place.worktree == name && window.selected().is_some()
        });
        let session = harness.act_for(|window| window.selected().cloned());
        worktrees.push((name, session.expect("a session is shown")));
        assert_eq!(worktrees.len(), count);
    }
    let [(there, to), (here, from)] = &worktrees[..] else {
        unreachable!("two of them");
    };
    harness.report(to, AgentEvent::new(AgentEventKind::TurnStarted));

    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let hand_over = |summary: &str| {
        let message = "The user wants the bones to turn once, slowly, when a worktree is merged. \
                       It has to be possible to turn it off, in the settings of the window, and \
                       nothing moves when nothing happens.";
        client
            .hand_over(from, to, summary, message, false)
            .expect("it is handed over");
    };
    let told = |window: &Workspace, count: usize| {
        let of = |id: &SessionId| {
            let known = window.sessions.iter().find(|known| known.id == *id);
            known.map_or(0, |known| known.handovers.len())
        };
        (of(from), of(to)) == (count, count)
    };
    let has = |harness: &mut Harness, part: &'static str| {
        harness.draw();
        harness.act_for(move |window| window.drawn.at(part).is_some())
    };
    hand_over("Turn the bones");
    harness.wait_for_window("it is told", |window| told(window, 1));
    assert!(has(&mut harness, "end-handover"));
    harness.picture("handover_here");
    harness.click_on("message-of-handover");
    harness.draw();
    harness.picture("handover_with_its_message");

    // It leads to the agent it is for, where it can be taken back too.
    harness.click_on("show-handover");
    harness.wait_for_window("the other agent is shown", |window| {
        window.selected() == Some(to) && window.place.worktree == *there
    });
    assert!(has(&mut harness, "end-handover"));
    assert!(!has(&mut harness, "show-handover"));
    harness.picture("handover_there");
    harness.click_on("end-handover");
    harness.wait_for_window("it is withdrawn", |window| told(window, 0));

    // One that reaches nobody is said on the line of where it comes from.
    hand_over("Count the bones");
    harness.wait_for_window("it is told", |window| told(window, 1));
    client.close_session(to).expect("it is closed");
    harness.wait_for_window("it is lost", |window| {
        let known = window.sessions.iter().find(|known| known.id == *from);
        known.is_some_and(|known| {
            matches!(known.handovers[..], [ref one] if matches!(one.step, HandoverStep::Lost(_)))
        })
    });
    harness.picture("handover_lost");
    harness.click_on(&place("app", here));
    assert!(has(&mut harness, "end-handover"));
    harness.picture("handover_lost_here");
    harness.click_on("end-handover");
    harness.wait_for_window("it is put away", |window| {
        window
            .sessions
            .iter()
            .all(|known| known.handovers.is_empty())
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_says_that_its_work_is_ready_to_be_merged() {
    let mut harness = Harness::start("printf one; cat");
    // High enough for the line of the worktree above what is under the list.
    harness.resize(900., 320.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    harness.click_on("new-worktree:app");
    let name = harness.agree_to_the_name();
    harness.wait_for_window("the worktree is listed", |window| {
        window.worktrees.len() == 2 && window.sessions.len() == 2
    });
    let path = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.worktrees[1].path.clone()
        })
        .expect("window is open");
    let fix = std::path::PathBuf::from(&path);
    let mark = |ready| Action::MarkReady {
        name: name.clone(),
        repository: "app".to_owned(),
        path: path.clone(),
        ready,
    };
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];

    // Nothing was committed there: the daemon refuses, and says why.
    let asked = mark(true);
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("the refusal is said", |window| {
        matches!(
            &window.said,
            Some(Said::Refusal { what, why })
                if *what == format!("{name} is not ready to merge")
                    && why.contains("there is nothing to merge")
        )
    });
    harness.press("enter");

    // By hand, and taken back: the menu offers the one or the other.
    git(&fix, &commit);
    let asked = mark(true);
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("the worktree is ready", |window| {
        window.worktrees[1]
            .readiness
            .as_ref()
            .is_some_and(|readiness| readiness.is_ready() && readiness.summary.is_empty())
    });
    harness.right_click_on(&place("app", &name));
    harness.wait_for_window("the menu offers to take it back", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions.contains(&mark(false)))
    });
    harness.press("escape");
    let asked = mark(false);
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("the worktree is not ready any more", |window| {
        window.worktrees[1].readiness.is_none()
    });

    // By its agent, from the command line: the window hears of it, and
    // shows what was done.
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    client
        .mark_ready(&path, "the wheel scrolls the right way", None)
        .expect("it is ready");
    harness.wait_for_window("what was done is told", |window| {
        window.worktrees[1]
            .readiness
            .as_ref()
            .is_some_and(|readiness| readiness.summary == "the wheel scrolls the right way")
    });
    harness.picture("worktree_ready");

    // The main working tree moves on. Nothing tells the window but the next
    // thing the daemon does. In other words than the commit of the worktree:
    // made in the same second, it would be the same one.
    git(
        &app,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "elsewhere",
        ],
    );
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("the worktree is behind", |window| {
        window.worktrees[1]
            .readiness
            .as_ref()
            .is_some_and(|readiness| readiness.behind == 1)
    });
    harness.picture("worktree_behind");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repository_without_a_tab_offers_a_terminal_an_agent_or_a_worktree() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let main = Place::new("app", "");
    let show = |harness: &mut Harness| {
        let place = Place::new("app", "");
        harness.act(move |window, w, cx| window.select_place(place, w, cx));
        harness.draw();
    };
    harness.resize(1100., 560.);
    show(&mut harness);
    harness.wait_for_marble();
    harness.picture("empty_repository_without_agents");
    harness.install_agent("claude");
    harness.install_agent("codex");
    show(&mut harness);
    harness.wait_for_marble();
    harness.picture("empty_repository");

    // One under the other, and the agents beside one another.
    let terminal = harness.part("first-terminal");
    let claude = harness.part("first:Claude Code");
    let codex = harness.part("first:Codex");
    let worktree = harness.part("first-worktree");
    assert!(worktree.bottom() < terminal.top() && terminal.bottom() < claude.top());
    assert!(claude.top() == codex.top() && claude.right() < codex.left());

    // A worktree asks for its name first, with the agent that is preferred.
    harness.click_on("first-worktree");
    harness.wait_for_window("a name is proposed", |window| {
        window.naming.as_ref().is_some_and(|prompt| {
            prompt.is_untouched() && prompt.runs.program()[0].ends_with("/claude")
        })
    });
    harness.press("escape");
    harness.wait_for_window("nothing is asked any more", |window| {
        window.naming.is_none()
    });

    // An agent starts in the repository itself: no worktree is made.
    harness.click_on("first:Codex");
    harness.wait_for_window("the agent has a tab", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    let path = app.to_string_lossy().into_owned();
    harness.act(move |window, _, _| {
        assert_eq!(window.worktrees.len(), 1);
        assert_eq!(window.place, main);
        assert_eq!(window.sessions[1].cwd, path);
        assert!(window.sessions[1].program.ends_with("codex"));
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_is_made_from_the_line_of_its_repository_and_its_branch_is_renamed() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");

    // No agent is installed: the `+` of the repository asks for the name
    // of a worktree that opens with a terminal. One is proposed, and
    // nothing is made until it is agreed to.
    harness.click_on("new-worktree:app");
    harness.wait_for_window("a name is proposed", |window| {
        window
            .naming
            .as_ref()
            .is_some_and(|prompt| prompt.is_untouched() && prompt.runs == Runs::Terminal)
    });
    harness.resize(900., 520.);
    harness.picture("worktree_name_asked");
    harness.press("escape");
    harness.wait_for_window("nothing is asked any more", |window| {
        window.naming.is_none()
    });
    harness.act(|window, _, _| assert_eq!((window.worktrees.len(), window.sessions.len()), (1, 1)));
    harness.click_on("new-worktree:app");
    let proposed = harness.agree_to_the_name();
    harness.wait_for_window("the worktree is listed, and shown", |window| {
        window.worktrees.len() == 2
            && window.sessions.len() == 2
            && window.place == Place::of_worktree(&window.worktrees[1])
            && window.selected() == Some(&window.sessions[1].id)
    });
    let (made, tab) = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            (window.worktrees[1].clone(), window.sessions[1].clone())
        })
        .expect("window is open");
    assert_eq!(made.name, proposed);
    assert_eq!(made.branch, made.name);
    assert!(std::path::Path::new(&made.path).is_dir());
    assert_eq!(
        (tab.repository.as_str(), &tab.worktree, &tab.cwd),
        ("app", &made.name, &made.path)
    );
    assert_eq!(
        harness.rows(),
        [
            Row::Terminals,
            Row::Separator,
            repository("app"),
            line("app", "", Some(0), false),
            line("app", &made.name, Some(1), true),
        ]
    );
    harness.picture("worktree_made");

    // The menu of its line: a tab there, another name for its branch, and
    // its removal.
    let rename = |branch: &str| Action::RenameBranch {
        repository: "app".to_owned(),
        worktree: made.name.clone(),
        branch: branch.to_owned(),
    };
    let offered = [
        Action::NewTab {
            place: Place::new("app", &made.name),
            runs: Runs::Terminal,
        },
        Action::ShowChanges(Place::new("app", &made.name)),
        Action::MarkReady {
            name: made.branch.clone(),
            repository: "app".to_owned(),
            path: made.path.clone(),
            ready: true,
        },
        rename(&made.branch),
        Action::RemoveWorktree {
            repository: "app".to_owned(),
            worktree: made.name.clone(),
        },
    ];
    harness.right_click_on(&place("app", &made.name));
    harness.wait_for_window("the menu of the worktree is open", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == offered)
    });

    // The name is asked in a line that starts as the one the branch has.
    let asked = rename(&made.branch);
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("the name is asked", |window| {
        window
            .renaming
            .as_ref()
            .is_some_and(|prompt| prompt.text() == made.branch)
    });
    harness.picture("branch_rename_asked");
    harness.press("ctrl-u s c r o l l enter");
    harness.wait_for_window("the branch has its name", |window| {
        window.renaming.is_none() && window.worktrees[1].branch == "scroll"
    });
    // The worktree is where it was, and so is what runs in it.
    harness.act(|window, _, _| {
        assert_eq!(window.worktrees[1].name, made.name);
        assert_eq!(window.worktrees[1].path, made.path);
        assert_eq!(window.sessions[1].worktree, made.name);
        assert_eq!(window.place, Place::new("app", &made.name));
        assert_eq!(window.selected(), Some(&tab.id));
    });
    git(
        &app,
        &["rev-parse", "--verify", "--quiet", "refs/heads/scroll"],
    );
    harness.picture("branch_renamed");

    // A name that cannot be one is refused, and the reason is said.
    let asked = rename("scroll");
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.press("ctrl-u . . enter");
    harness.wait_for_window("the refusal is said", |window| {
        matches!(
            &window.said,
            Some(Said::Refusal { what, why })
                if what == "The branch scroll was not renamed"
                    && why.contains("cannot be the name of a branch")
        )
    });
    harness.press("enter");
    harness.wait_for_window("the refusal is closed", |window| window.said.is_none());

    // Escape leaves the branch as it is.
    let asked = rename("scroll");
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.press("x escape");
    harness.wait_for_window("nothing is asked any more", |window| {
        window.renaming.is_none()
    });
    harness.act(|window, w, cx| {
        window.worktrees.clear();
        window.list_worktrees(w, cx);
    });
    harness.wait_for_window("the branch kept its name", |window| {
        window.worktrees.len() == 2 && window.worktrees[1].branch == "scroll"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn agents_are_chosen_in_the_window_and_started_in_tabs() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let terminal = |place: Place| Action::NewTab {
        place,
        runs: Runs::Terminal,
    };

    // The window asked which agents there are. None is installed where the
    // tests look: a terminal is all there is to open.
    harness.wait_for_window("the agents are known", |window| window.agents.len() == 4);
    harness.act(|window, _, _| {
        assert!(
            window
                .agents
                .iter()
                .all(|agent| !agent.installed && !agent.offered && !agent.preferred)
        );
        assert_eq!(
            menu::to_start(&Place::default(), &window.agents),
            [terminal(Place::default())]
        );
    });

    // A choice that a later Gypaete kept is not one this one reads: the
    // window knows why the agents are not listed, and a terminal is still
    // there to open.
    let data = harness.connector.runtime_dir.path().join("data");
    std::fs::create_dir_all(&data).expect("create the data directory");
    let kept = data.join("agents.json");
    std::fs::write(&kept, r#"{"version":2}"#).expect("write a choice");
    harness.act(|window, w, cx| window.list_agents(w, cx));
    harness.wait_for_window("why the agents are not listed", |window| {
        window
            .agents_unknown
            .as_deref()
            .is_some_and(|reason| reason.contains("version 2"))
    });
    harness.act(|window, _, _| {
        assert_eq!(
            menu::to_start(&Place::default(), &window.agents),
            [terminal(Place::default())]
        );
    });
    std::fs::remove_file(&kept).expect("remove the choice");
    harness.act(|window, w, cx| window.list_agents(w, cx));
    harness.wait_for_window("the agents are listed again", |window| {
        window.agents.len() == 4 && window.agents_unknown.is_none()
    });

    // Two are installed: both are offered, and the first is preferred.
    harness.install_agent("claude");
    harness.install_agent("codex");
    // Of each agent that is installed: its name, whether it is offered,
    // and whether it is preferred.
    let chosen = |window: &Workspace| -> Vec<(String, bool, bool)> {
        window
            .agents
            .iter()
            .filter(|agent| agent.installed)
            .map(|agent| (agent.name.clone(), agent.offered, agent.preferred))
            .collect()
    };
    let is = |window: &Workspace, expected: [(&str, bool, bool); 2]| {
        chosen(window)
            == expected.map(|(name, offered, preferred)| (name.to_owned(), offered, preferred))
    };
    harness.wait_for_window("what is installed is offered", |window| {
        is(window, [("claude", true, true), ("codex", true, false)])
    });

    // They are chosen where the terminal is, which what is typed does not
    // reach meanwhile.
    harness.resize(1100., 560.);
    harness.click_on("settings");
    harness.wait_for_window("the agents are shown", |window| window.in_settings);
    harness.picture("agents");
    harness.press("x");
    // One is no longer offered, and so no longer preferred.
    harness.click_on("offer:claude");
    harness.wait_for_window("the first is no longer offered", |window| {
        is(window, [("claude", false, false), ("codex", true, false)])
    });
    // Preferring one offers it.
    harness.click_on("prefer:claude");
    harness.wait_for_window("the first is preferred, and offered", |window| {
        is(window, [("claude", true, true), ("codex", true, false)])
    });
    harness.click_on("offer:codex");
    harness.wait_for_window("the second is no longer offered", |window| {
        is(window, [("claude", true, true), ("codex", false, false)])
    });
    harness.picture("agents_chosen");
    // The version is at their end, and a click copies it. The window is high
    // enough for all of them to be seen.
    harness.resize(1100., 1400.);
    harness.picture("version_in_settings");
    harness.click_on("version-in-full");
    let copied = harness.clipboard().expect("it is copied");
    let number = env!("CARGO_PKG_VERSION");
    assert!(
        copied.starts_with(&format!("Gypaete {number}")),
        "{copied:?}"
    );
    harness.press("escape");
    harness.wait_for_window("the terminal is shown again", |window| !window.in_settings);
    assert_eq!(harness.screen().row_text(0), "one");
    harness.resize(1100., 560.);
    // Its number under the list copies the same.
    harness.write_clipboard("something else");
    harness.click_on("version");
    assert_eq!(harness.clipboard(), Some(copied));

    // The `+` of the tabs offers a terminal, then the agent.
    let offered = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            menu::to_start(&Place::default(), &window.agents)
        })
        .expect("window is open");
    assert_eq!(offered.len(), 2);
    assert_eq!(offered[0], terminal(Place::default()));
    assert_eq!(offered[1].label(), "Claude Code");
    let clicked = harness.middle_of_part("new-tab");
    harness.click_at(clicked);
    harness.wait_for_window("what a tab can run is offered", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == offered)
    });
    harness.picture("new_tab_menu");
    harness.click_at(clicked + point(px(20.), px(54.)));
    harness.wait_for_window("the agent has a tab", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    harness.wait_until("the agent runs", |snapshot| {
        snapshot.row_text(0).starts_with("agent claude in /")
    });
    let loose = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions[1].id.clone()
        })
        .expect("window is open");

    // The `+` of a repository makes a worktree with the agent that is
    // preferred in it.
    add_a_repository(&mut harness, "app");
    harness.click_on("new-worktree:app");
    // What is typed takes the place of the name that is proposed.
    harness.wait_for_window("a name is proposed", |window| window.naming.is_some());
    harness.press("s c r o l k backspace l enter");
    harness.wait_for_window("the worktree is listed, and shown", |window| {
        window.worktrees.len() == 2
            && window.worktrees[1].branch == "scroll"
            && window.sessions.len() == 3
            && window.place == Place::of_worktree(&window.worktrees[1])
    });
    let made = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.worktrees[1].clone())
        .expect("window is open");
    harness.wait_until("the agent runs in the worktree", |snapshot| {
        snapshot.row_text(0) == format!("agent claude in {}", made.path)
    });
    let agent = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.selected().cloned())
        .expect("window is open")
        .expect("a tab is shown");

    // Ctrl+Shift+T opens a terminal beside it, in the same worktree.
    harness.press("ctrl-shift-t");
    harness.wait_for_window("the worktree has two tabs", |window| {
        window.place == Place::new("app", &made.name)
            && window.tabs().count() == 2
            && window.selected().is_some_and(|shown| *shown != agent)
    });
    let beside = harness
        .window
        .update(&mut harness.cx, |window, _, _| window.selected().cloned())
        .expect("window is open")
        .expect("a tab is shown");
    harness.act(|window, _, _| {
        let tab = window
            .sessions
            .iter()
            .find(|session| session.id == beside)
            .expect("the terminal is listed");
        assert_eq!(tab.cwd, made.path);
        assert_eq!(tab.worktree, made.name);
    });
    harness.wait_for_marble();
    harness.picture("tabs_of_a_worktree");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_for_marble();
    harness.picture("tabs_of_a_worktree_dark");

    // Ctrl+Tab goes from one tab to the other, and stays in the worktree.
    harness.press("ctrl-tab");
    harness.wait_for_window("the agent again", |window| {
        window.selected() == Some(&agent)
    });
    harness.press("ctrl-tab");
    harness.wait_for_window("the terminal again", |window| {
        window.selected() == Some(&beside)
    });
    harness.press("ctrl-shift-tab");
    harness.wait_for_window("the agent once more", |window| {
        window.selected() == Some(&agent)
    });

    // Each place shows the tab that was last looked at there.
    harness.click_on(TERMINALS);
    harness.wait_for_window("what is in no repository", |window| {
        window.place == Place::default() && window.selected() == Some(&loose)
    });
    harness.click_on(&place("app", &made.name));
    harness.wait_for_window("the worktree, and its agent", |window| {
        window.place == Place::new("app", &made.name) && window.selected() == Some(&agent)
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn tabs_are_dragged_to_share_a_page() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    for (script, text) in [("printf two; cat", "two"), ("printf three; cat", "three")] {
        harness.start_session(script);
        harness.wait_until("the session", |snapshot| snapshot.row_text(0) == text);
    }
    harness.wait_for_window("the three are tabs, and the last is shown", |window| {
        window.sessions.len() == 3 && window.selected() == Some(&window.sessions[2].id)
    });
    let ids: Vec<SessionId> = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions.iter().map(|tab| tab.id.clone()).collect()
        })
        .expect("window is open");
    let [one, two, three] = [&ids[0], &ids[1], &ids[2]];
    // The terminals of the page that is shown, from left to right and from
    // top to bottom.
    let panes = |window: &Workspace| -> Vec<SessionId> {
        window.panes().iter().map(|pane| pane.id.clone()).collect()
    };
    let pages = |window: &Workspace| window.pages.of(&window.place).len();
    let pane = |id: &SessionId| format!("pane:{id}");
    let near = |one: Pixels, other: Pixels| (one - other).abs() <= px(1.5);

    // While a tab is held over a terminal, where it would go is shown, and
    // nothing has moved.
    harness.act(|window, _, _| assert!(window.panes().is_empty()));
    let from = harness.middle_of_part(&format!("tab:{one}"));
    let shown = harness.part("shown");
    let left = point(shown.left() + px(30.), shown.center().y);
    harness.hold(from, left);
    harness.picture("tab_held_over_a_terminal");
    harness.act(|window, _, _| assert!(window.panes().is_empty()));
    // Let go over its own tab, it was only clicked.
    harness.drag_to(from);
    harness.release_button_at(from);
    harness.wait_for_window("the first is shown alone", |window| {
        window.panes().is_empty() && window.selected() == Some(one)
    });
    harness.click_on(&format!("tab:{three}"));
    harness.wait_for_window("the third again", |window| window.selected() == Some(three));

    // Let go near the left edge, it is at the left of what was there, with
    // as much room, and has the keys. The two are one page, and one tab.
    harness.drag_tab(one, "shown", (0.05, 0.5));
    harness.wait_for_window("two terminals share a page", |window| {
        panes(window) == [one.clone(), three.clone()]
            && window.selected() == Some(one)
            && pages(window) == 2
    });
    let (left, right) = (harness.part(&pane(one)), harness.part(&pane(three)));
    assert!(left.right() <= right.left(), "{left:?} {right:?}");
    assert!(
        near(left.size.width, right.size.width),
        "{left:?} {right:?}"
    );
    assert_eq!(
        harness.part(&format!("tab:{one}")),
        harness.part(&format!("tab:{three}"))
    );
    // Each has a bar above it.
    let bar = harness.part(&format!("bar:{three}"));
    assert!(near(bar.top(), right.top()) && near(bar.size.width, right.size.width));
    harness.press("x");
    harness.wait_until("the keys go to the first", |snapshot| {
        snapshot.row_text(0) == "onex"
    });

    // Near the lower edge of the second one, it is under it.
    harness.drag_tab(two, &pane(three), (0.5, 0.95));
    harness.wait_for_window("the three share a page", |window| {
        panes(window) == [one.clone(), three.clone(), two.clone()]
            && window.selected() == Some(two)
            && pages(window) == 1
    });
    let [first, above, below] = [one, three, two].map(|id| harness.part(&pane(id)));
    assert!(near(above.left(), below.left()) && above.bottom() <= below.top());
    assert!(near(above.size.height, below.size.height));
    assert!(near(first.size.height, shown.size.height), "{first:?}");
    harness.picture("three_share_a_page");

    // A click gives the keys, and so do Ctrl+Shift and the arrows, to the
    // terminal on that side.
    harness.click_on(&pane(three));
    harness.wait_for_window("the third has the keys", |window| {
        window.selected() == Some(three)
    });
    harness.press("ctrl-shift-down");
    harness.wait_for_window("the one under it", |window| window.selected() == Some(two));
    harness.press("ctrl-shift-left");
    harness.wait_for_window("the first", |window| window.selected() == Some(one));
    harness.press("ctrl-shift-left");
    harness.press("ctrl-shift-right");
    harness.wait_for_window("the one at the top right", |window| {
        window.selected() == Some(three)
    });
    harness.press("ctrl-shift-up");
    harness.act(|window, _, _| assert_eq!(window.selected(), Some(three)));
    harness.click_on(&pane(one));

    // What is between the columns is dragged: the first has more room.
    let divider = "divider:[]:1";
    let from = harness.middle_of_part(divider);
    let to = from + point(px(150.), px(0.));
    harness.hold(from, to);
    harness.release_button_at(to);
    let wider = harness.part(&pane(one));
    assert!(
        near(wider.size.width, first.size.width + px(150.)),
        "{wider:?} was {first:?}"
    );
    // Those that are one above the other are as wide as each other, and
    // the line between them is moved on its own.
    let inner = "divider:[1]:1";
    let from = harness.middle_of_part(inner);
    let to = from - point(px(0.), px(80.));
    harness.hold(from, to);
    harness.release_button_at(to);
    let (top, bottom) = (harness.part(&pane(three)), harness.part(&pane(two)));
    assert!(near(top.size.width, bottom.size.width));
    assert!(
        near(top.size.height, above.size.height - px(80.)),
        "{top:?}"
    );
    assert!(near(harness.part(&pane(one)).size.width, wider.size.width));
    harness.picture("room_was_given");
    // However far it is dragged, what is on the other side keeps room
    // enough for its page to show all of them: some twenty columns.
    let from = harness.middle_of_part(divider);
    harness.hold(from, from + point(px(2000.), px(0.)));
    harness.release_button_at(from + point(px(2000.), px(0.)));
    let least = harness.part(&pane(three)).size.width;
    assert!(least > px(150.) && least < px(300.), "{least:?}");
    harness.act(|window, _, _| assert!(window.drawn.at("cramped").is_none()));

    // Two clicks put it back in the middle, and only that one.
    harness.click_twice_on(divider);
    assert!(near(harness.part(&pane(one)).size.width, first.size.width));
    assert!(near(
        harness.part(&pane(three)).size.height,
        top.size.height
    ));
    // None of it was for the terminals: the keys are where they were.
    harness.act(|window, _, _| assert_eq!(window.selected(), Some(one)));

    // The terminal at the bottom right has the keys, and a tab is opened:
    // it is a page of its own, and the page of the three is left as it was.
    harness.click_on(&pane(two));
    harness.press("ctrl-shift-t");
    harness.wait_for_window("a fourth tab, alone on its page", |window| {
        window.sessions.len() == 4
            && window.panes().is_empty()
            && pages(window) == 2
            && window
                .selected()
                .is_some_and(|shown| ![one, two, three].contains(&shown))
    });
    let fourth = harness.act_for(|window| window.selected().cloned().expect("a tab"));
    harness.picture("a_new_tab_is_a_page_of_its_own");
    // Going back finds the three as they were, with the keys where they
    // were left.
    harness.click_on(&format!("tab:{one}"));
    harness.wait_for_window("the three are back as they were", |window| {
        panes(window) == [one.clone(), three.clone(), two.clone()] && window.selected() == Some(two)
    });
    assert!(near(harness.part(&pane(one)).size.width, first.size.width));
    // So does what leads to a terminal from elsewhere: it shows its page.
    harness.click_on(&format!("tab:{fourth}"));
    harness.act(|window, w, cx| window.select(three.clone(), w, cx));
    harness.wait_for_window("the page of the third", |window| {
        panes(window) == [one.clone(), three.clone(), two.clone()]
            && window.selected() == Some(three)
    });

    // Ctrl+Tab goes from page to page, to the terminal that has the keys
    // there.
    harness.press("ctrl-tab");
    harness.wait_for_window("the fourth", |window| window.selected() == Some(&fourth));
    harness.press("ctrl-tab");
    harness.wait_for_window("the third again", |window| window.selected() == Some(three));

    // One that is closed leaves its room to the others.
    harness.press("ctrl-shift-w enter");
    harness.wait_for_window("two are left", |window| {
        panes(window) == [one.clone(), two.clone()] && window.selected() == Some(two)
    });

    // The tab of the page closes all of it; the bar of one of them takes it
    // to a page of its own.
    assert_eq!(menu::of_tab(one, true), [Action::ClosePage(one.clone())]);
    assert_eq!(
        menu::of_bar(one),
        [
            Action::OwnPage(one.clone()),
            Action::CloseSession(one.clone()),
        ]
    );
    let apart = Action::OwnPage(one.clone());
    harness.act(|window, w, cx| window.choose(apart, w, cx));
    harness.wait_for_window("the first is on a page of its own", |window| {
        window.panes().is_empty() && window.selected() == Some(one) && pages(window) == 3
    });
    let order: Vec<SessionId> = harness.act_for(|window| {
        let pages = window.pages.of(&window.place).iter();
        pages.map(|page| page.tabs()[0].clone()).collect()
    });
    assert_eq!(order, [two.clone(), one.clone(), fourth.clone()]);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn terminals_are_taken_apart_and_brought_together_over_the_tabs() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    let ids: Vec<SessionId> =
        harness.act_for(|window| window.sessions.iter().map(|tab| tab.id.clone()).collect());
    let [one, two] = [&ids[0], &ids[1]];
    let pages = |window: &Workspace| -> Vec<Vec<SessionId>> {
        let pages = window.pages.of(&window.place).iter();
        pages
            .map(|page| page.tabs().into_iter().cloned().collect())
            .collect()
    };
    harness.drag_tab(one, "shown", (0.05, 0.5));
    harness.wait_for_window("the two share a page", |window| {
        pages(window) == [vec![one.clone(), two.clone()]]
    });
    harness.start_session("printf three; cat");
    harness.wait_until("the third session", |snapshot| {
        snapshot.row_text(0) == "three"
    });
    let three = harness.act_for(|window| window.selected().cloned().expect("a tab"));
    harness.click_on(&format!("tab:{one}"));

    // The bar of a terminal, dragged after the last tab, makes it a page of
    // its own there: a line shows where.
    let from = harness.middle_of_part(&format!("bar:{two}"));
    let after = harness.part("after-tabs");
    let to = point(after.left() + px(20.), after.center().y);
    harness.hold(from, to);
    harness.part("insertion:2");
    harness.picture("a_terminal_held_after_the_tabs");
    harness.release_button_at(to);
    harness.wait_for_window("the second is a page of its own, at the end", |window| {
        pages(window) == [vec![one.clone()], vec![three.clone()], vec![two.clone()]]
            && window.selected() == Some(two)
    });

    // So it is over the tab of its own page, on the side of it where it is
    // held, and anywhere else in the bar.
    let middle = |harness: &mut Harness, id: &SessionId, x: f32| {
        let tab = harness.part(&format!("tab:{id}"));
        point(tab.left() + tab.size.width * x, tab.center().y)
    };
    for (x, order) in [
        (Some(0.4), [two, one, &three]),
        (Some(0.6), [one, two, &three]),
        (None, [one, two, &three]),
    ] {
        harness.click_on(&format!("tab:{one}"));
        harness.drag_tab(two, "shown", (0.95, 0.5));
        harness.wait_for_window("the two share a page again", |window| {
            pages(window) == [vec![one.clone(), two.clone()], vec![three.clone()]]
        });
        // Taken at its far end, its name is under the pointer.
        let bar = harness.part(&format!("bar:{two}"));
        let from = point(bar.right() - px(30.), bar.center().y);
        let to = match x {
            Some(x) => middle(&mut harness, one, x),
            None => middle(&mut harness, one, 0.) - point(px(12.), px(0.)),
        };
        harness.hold(from, to);
        if x.is_some() {
            harness.part(if order[0] == two {
                "insertion:0"
            } else {
                "insertion:1"
            });
            harness.picture("a_terminal_held_over_its_own_tab");
        }
        harness.release_button_at(to);
        harness.wait_for_window("the second has a page of its own", |window| {
            pages(window) == order.map(|id| vec![id.clone()]) && window.selected() == Some(two)
        });
    }
    harness.act(|window, w, cx| {
        window.pages.move_page(two, 3);
        window.select(two.clone(), w, cx);
    });

    // A tab dragged to the start of the tabs is put there.
    let tab = harness.part(&format!("tab:{one}"));
    let start = point(tab.left() + px(3.), tab.center().y);
    let from = harness.middle_of_part(&format!("tab:{three}"));
    harness.hold(from, start);
    harness.release_button_at(start);
    harness.wait_for_window("the third is first", |window| {
        pages(window) == [vec![three.clone()], vec![one.clone()], vec![two.clone()]]
    });

    // Held over the tab of another page, that page opens, and what is
    // dragged is let go on a side of its terminal.
    harness.click_on(&format!("tab:{two}"));
    let from = harness.middle_of_part(&format!("tab:{two}"));
    let over = harness.middle_of_part(&format!("tab:{one}"));
    harness.hold(from, over);
    harness.act(|window, _, _| assert_eq!(window.selected(), Some(two)));
    harness.cx.advance_clock(Duration::from_millis(700));
    harness.draw();
    harness.wait_for_window("the page of the first opens", |window| {
        window.selected() == Some(one)
    });
    let shown = harness.part("shown");
    let right = point(shown.right() - px(30.), shown.center().y);
    harness.drag_to(right);
    harness.picture("held_over_a_tab_then_on_a_terminal");
    harness.release_button_at(right);
    harness.wait_for_window("the second is beside the first", |window| {
        pages(window) == [vec![three.clone()], vec![one.clone(), two.clone()]]
            && window.selected() == Some(two)
    });

    // Let go on the middle of a tab at once, it goes beside the terminal
    // that has the keys there, on its longer side: under it here.
    harness.click_on(&format!("tab:{three}"));
    let from = harness.middle_of_part(&format!("tab:{three}"));
    let over = harness.middle_of_part(&format!("tab:{one}"));
    harness.hold(from, over);
    harness.release_button_at(over);
    harness.wait_for_window("the third is under the second", |window| {
        pages(window) == [vec![one.clone(), two.clone(), three.clone()]]
            && window.selected() == Some(&three)
    });
    let (two_pane, three_pane) = (
        harness.part(&format!("pane:{two}")),
        harness.part(&format!("pane:{three}")),
    );
    assert!(
        two_pane.bottom() <= three_pane.top(),
        "{two_pane:?} {three_pane:?}"
    );

    // A terminal is opened at the right of the one that has the keys, or
    // under it, on its page.
    harness.click_on(&format!("pane:{one}"));
    harness.press("ctrl-shift-o");
    harness.wait_for_window("a fourth at the right of the first", |window| {
        let page = &pages(window)[0];
        page.len() == 4
            && page[0] == *one
            && window.selected() == Some(&page[1])
            && window.sessions.len() == 4
    });
    harness.press("ctrl-shift-e");
    harness.wait_for_window("a fifth under the fourth", |window| {
        let page = &pages(window)[0];
        page.len() == 5 && window.selected() == Some(&page[2])
    });
    harness.picture("five_on_a_page");

    // Where there is too little room for each, the one that has the keys
    // is shown alone, under the bars of all of them; back with the room.
    harness.resize(700., 700.);
    harness.part("cramped");
    harness.picture("a_cramped_page");
    harness.click_on(&format!("bar:{one}"));
    harness.wait_for_window("a click on a bar shows that one", |window| {
        window.selected() == Some(one)
    });
    harness.part(&format!("pane:{one}"));
    harness.resize(1100., 700.);
    harness.draw();
    harness.act(|window, _, _| {
        assert!(window.drawn.at("cramped").is_none());
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_tab_that_is_shown_is_dragged_beside_the_one_before_it() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let ids = |harness: &mut Harness| -> Vec<SessionId> {
        harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                window.sessions.iter().map(|tab| tab.id.clone()).collect()
            })
            .expect("window is open")
    };
    let panes = |window: &Workspace| -> Vec<SessionId> {
        window.panes().iter().map(|pane| pane.id.clone()).collect()
    };

    // Alone in its place, it has nothing to share the room with.
    let one = ids(&mut harness).remove(0);
    harness.drag_tab(&one, "shown", (0.05, 0.5));
    harness.act(|window, _, _| assert!(window.panes().is_empty()));

    for (script, text) in [("printf two; cat", "two"), ("printf three; cat", "three")] {
        harness.start_session(script);
        harness.wait_until("the session", |snapshot| snapshot.row_text(0) == text);
    }
    harness.wait_for_window("the three are tabs", |window| window.sessions.len() == 3);
    let ids = ids(&mut harness);
    let [one, three] = [&ids[0], &ids[2]];
    // The first was looked at before the third, whose neighbour is the
    // second.
    harness.click_on(&format!("tab:{one}"));
    harness.click_on(&format!("tab:{three}"));
    harness.wait_for_window("the third is shown", |window| {
        window.selected() == Some(three)
    });

    let from = harness.middle_of_part(&format!("tab:{three}"));
    let shown = harness.part("shown");
    let right = point(shown.right() - px(30.), shown.center().y);
    harness.hold(from, right);
    harness.picture("the_tab_shown_held_over_its_terminal");
    harness.release_button_at(right);
    harness.wait_for_window("the first has the rest", |window| {
        panes(window) == [one.clone(), three.clone()] && window.selected() == Some(three)
    });
    harness.press("x");
    harness.wait_until("the keys go to the one that was dragged", |snapshot| {
        snapshot.row_text(0) == "threex"
    });

    // The tab of a page that holds several goes nowhere on that page.
    harness.drag_tab(three, &format!("pane:{three}"), (0.5, 0.05));
    harness.act(|window, _, _| {
        assert_eq!(panes(window), [one.clone(), three.clone()]);
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_edge_of_the_list_is_dragged_and_fits_its_words() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 640.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    add_a_repository(&mut harness, "a-repository-with-a-very-long-name");
    for _ in 0..2 {
        harness.click_on("new-worktree:app");
        harness.agree_to_the_name();
        harness.wait_for_window("the worktree is there", |window| {
            window.selected().is_some() && window.place.is_attached()
        });
    }
    let left = |harness: &mut Harness| harness.part("shown").left();
    let standard = left(&mut harness);

    // Two clicks make room for the longest name, and two more give the
    // width it had, on the edge as on the marble under the list.
    harness.click_twice_on("list-edge");
    let fits = left(&mut harness);
    assert!(fits > standard, "{fits:?} {standard:?}");
    harness.wait_for_marble();
    harness.picture("list_that_fits_its_words");
    harness.click_twice_on("under-the-list");
    assert_eq!(left(&mut harness), standard);

    // It follows the pointer, and the terminal has the rest.
    let from = harness.middle_of_part("list-edge");
    let to = point(px(420.), from.y);
    harness.hold(from, to);
    harness.release_button_at(to);
    assert_eq!(left(&mut harness), px(420.));

    // Near the side it folds, and it unfolds when it is dragged back.
    let from = harness.middle_of_part("list-edge");
    let to = point(px(30.), from.y);
    harness.hold(from, to);
    harness.release_button_at(to);
    harness.wait_for_window("the list is folded", |window| window.panel.folded);
    harness.wait_for_marble();
    harness.picture("folded_list_with_worktrees");
    // The name of a repository leads to its main working tree.
    harness.click_on("repository:app");
    harness.wait_for_window("the repository is shown", |window| {
        window.place == Place::new("app", "")
    });
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_for_marble();
    harness.picture("folded_list_in_the_dark");
    let from = harness.middle_of_part("list-edge");
    let to = point(px(300.), from.y);
    harness.hold(from, to);
    harness.release_button_at(to);
    assert_eq!(left(&mut harness), px(300.));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_eye_makes_the_list_narrow_and_wide_again() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    let left = |harness: &mut Harness| harness.part("shown").left();
    let wide = left(&mut harness);
    let eye = harness.part("eye");

    harness.click_on("eye");
    harness.wait_for_window("the list is narrow", |window| window.panel.folded);
    let narrow = left(&mut harness);
    assert!(narrow < px(80.) && wide > px(200.), "{narrow:?} {wide:?}");
    // It is still under the pointer, to the pixel.
    assert_eq!(harness.part("eye"), eye);
    harness.wait_for_marble();
    harness.picture("narrow_list");
    // Its places are still there to be shown.
    harness.click_on(&place("app", ""));
    harness.wait_for_window("the repository is shown", |window| {
        window.place == Place::new("app", "")
    });
    // The eye stays in a window that is less high, or the list could not
    // be made wide again.
    harness.resize(1000., 200.);
    harness.click_on("eye");
    harness.wait_for_window("the list is wide", |window| !window.panel.folded);
    harness.resize(1000., 600.);
    assert_eq!(left(&mut harness), wide);
    assert_eq!(harness.part("eye"), eye);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_terminal_that_is_left_takes_its_tab_along() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.press("ctrl-shift-t");
    harness.wait_for_window("a terminal is a second tab", |window| {
        window.sessions.len() == 2 && window.selected() == Some(&window.sessions[1].id)
    });
    harness.press("e x i t enter");
    harness.wait_for_window("its tab is gone, and the other is shown", |window| {
        window.sessions.len() == 1 && window.selected() == Some(&window.sessions[0].id)
    });
    // It does not come back.
    harness.press("x");
    harness.wait_until("the first has the keys", |snapshot| {
        snapshot.row_text(0) == "onex"
    });
    harness.act(|window, _, _| assert_eq!(window.tabs().count(), 1));

    // So does an agent. It was the last tab of its place: what can be
    // opened there is offered again.
    harness.install_agent("claude");
    add_a_repository(&mut harness, "app");
    harness.act(|window, w, cx| window.select_place(Place::new("app", ""), w, cx));
    harness.click_on("first:Claude Code");
    harness.wait_until("the agent runs", |snapshot| {
        snapshot.row_text(0).starts_with("agent claude in ")
    });
    harness.press("ctrl-d");
    harness.wait_for_window("its tab is gone", |window| {
        window.sessions.len() == 1
            && window.place == Place::new("app", "")
            && window.selected().is_none()
    });
    harness.click_on(TERMINALS);

    // Any other program leaves its last screen to read.
    harness.start_session("printf 'last words'");
    harness.wait_until("what it said", |snapshot| {
        snapshot.row_text(0) == "last words"
    });
    harness.wait_for_window("it ended, and is still a tab", |window| {
        window.sessions.len() == 2 && window.sessions[1].exit.is_some()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repository_that_moved_is_looked_for() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let new = app.with_file_name("moved");
    std::fs::rename(&app, &new).expect("move the repository");

    // Nothing tells of it but the click on its line: no terminal is
    // offered there any more, but to look for it.
    harness.click_on(&place("app", ""));
    harness.wait_for_window("the repository is missing", |window| {
        window.place == Place::new("app", "") && window.is_missing(&window.place)
    });
    harness.wait_for_marble();
    harness.picture("repository_moved");
    harness.part("find-repository");
    harness.act(|window, _, _| {
        assert!(window.drawn.at("new-tab").is_none());
        assert!(window.drawn.at("new-worktree:app").is_none());
    });
    // Asked otherwise, nothing is started either.
    harness.press("ctrl-shift-t");
    harness.draw();
    harness.act(|window, _, _| {
        assert_eq!(window.sessions.len(), 1);
        assert!(window.shown_view().is_none());
    });
    let find = Action::FindRepository {
        repository: "app".to_owned(),
    };
    harness.right_click_on("repository:app");
    harness.wait_for_window("its menu offers it too", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions[0] == find)
    });
    harness.press("escape");

    // Where there is none, it is said, and it is still looked for.
    let wrong = app.with_file_name("agents");
    std::fs::create_dir_all(&wrong).expect("create a directory");
    let relocate = |folder: std::path::PathBuf| {
        move |window: &mut Workspace, w: &mut Window, cx: &mut Context<Workspace>| {
            window.relocate_repository("app".to_owned(), folder, w, cx);
        }
    };
    harness.act(relocate(wrong));
    harness.wait_for_window("the refusal is said", |window| {
        matches!(
            &window.said,
            Some(Said::Refusal { what, why })
                if what == "app was not found there" && why.contains("not in a git repository")
        )
    });
    harness.press("enter");

    // Where it is, a terminal opens again, under the same name.
    harness.act(relocate(new.clone()));
    harness.wait_for_window("the repository is found", |window| {
        !window.is_missing(&Place::new("app", ""))
    });
    harness.click_on("new-tab");
    harness.wait_for_window("a terminal is there", |window| {
        window.sessions.len() == 2
            && window.sessions[1].repository == "app"
            && std::path::Path::new(&window.sessions[1].cwd) == new
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_line_of_a_worktree_whose_folder_is_gone_only_offers_its_removal() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let old = app.with_file_name("old");
    git(
        &app,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "old",
            &old.to_string_lossy(),
        ],
    );
    harness.click_on(&place("app", ""));
    harness.wait_for_window("the worktree is listed", |window| {
        window.worktrees.len() == 2
    });
    std::fs::remove_dir_all(&old).expect("remove the worktree by hand");
    harness.click_on(&place("app", "old"));
    harness.wait_for_window("it is gone", |window| {
        window.place == Place::new("app", "old") && window.is_missing(&window.place)
    });
    harness.picture("worktree_gone");
    harness.right_click_on(&place("app", "old"));
    let remove = Action::RemoveWorktree {
        repository: "app".to_owned(),
        worktree: "old".to_owned(),
    };
    harness.wait_for_window("only its removal is offered", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == [remove.clone()])
    });
    harness.act(|window, w, cx| window.choose(remove, w, cx));
    harness.press("enter");
    harness.wait_for_window("it left the list", |window| {
        window.worktrees.len() == 1 && window.place == Place::new("app", "")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_mark_of_an_agent_that_works_turns() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let agent = Runs::Agent {
        label: "Claude Code".to_owned(),
        program: harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                let found = window.agents.iter().find(|agent| agent.name == "claude");
                found.expect("the agent is listed").program.clone()
            })
            .expect("window is open"),
    };
    harness.act(|window, w, cx| window.open_tab(&Place::default(), &agent, w, cx));
    harness.wait_for_window("the agent has a tab", |window| window.sessions.len() == 2);
    let session = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            window.sessions[1].id.clone()
        })
        .expect("window is open");
    let tab = harness.part(&format!("tab:{session}"));
    // The mark, which is at the start of its tab.
    let mark = |harness: &mut Harness| {
        harness.draw();
        let image = harness.picture("working");
        let scale = harness
            .cx
            .update_window(harness.window.into(), |_, window, _| window.scale_factor())
            .expect("window is open");
        let at = |length: Pixels| (length.as_f32() * scale) as u32;
        let (width, height) = (at(px(32.)), at(tab.size.height));
        image::imageops::crop_imm(&image, at(tab.left()), at(tab.top()), width, height).to_image()
    };
    // Nothing is drawn again while nothing works.
    harness.act(|window, _, _| assert!(!window.is_turning()));
    let idle = mark(&mut harness);
    harness.cx.advance_clock(Duration::from_millis(100));
    assert!(mark(&mut harness) == idle);

    let working = AgentEvent::new(AgentEventKind::TurnStarted);
    harness.report(&session, working);
    harness.wait_for_window("the agent works", |window| {
        window.sessions[1].status == Status::Working && window.is_turning()
    });
    let before = mark(&mut harness);
    // It rests for a part of its turn.
    let moved = (0..20).any(|_| {
        harness.cx.advance_clock(Duration::from_millis(100));
        mark(&mut harness) != before
    });
    assert!(moved, "the mark did not move");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_stopped_tab_is_started_from_its_column() {
    let mut harness = Harness::start(r"printf 'one\r\n'; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.start_session(r"printf 'two\r\n'; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.wait_for_window("both are tabs", |window| window.sessions.len() == 2);
    harness.run_programs_again_without_asking();

    // Everything is stopped, and Gypaete opened again: both tabs are
    // there, stopped, one at a time as in any new window.
    harness.stop_everything();
    harness.start_daemon();
    harness.reopen_window();
    harness.wait_for_window("both are listed, stopped", |window| {
        window.sessions.len() == 2 && window.sessions.iter().all(|tab| tab.stopped)
    });
    let ids: Vec<SessionId> = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            assert!(window.panes().is_empty());
            window.sessions.iter().map(|tab| tab.id.clone()).collect()
        })
        .expect("window is open");

    // Side by side, each says that it is stopped, and nothing is started.
    harness.wait_for_window("the second is shown", |window| {
        window.selected() == Some(&ids[1])
    });
    harness.drag_tab(&ids[0], "shown", (0.05, 0.5));
    harness.wait_for_window("both are side by side", |window| {
        window.panes().len() == 2 && window.selected() == Some(&ids[0])
    });
    // One that is dragged is only shown, and the keys go to the other.
    harness.press("ctrl-shift-right");
    harness.picture("stopped_side_by_side");
    harness.act(|window, _, _| {
        assert!(window.sessions.iter().all(|tab| tab.stopped));
        assert_eq!(window.selected(), Some(&ids[1]));
    });

    // A click in the column of one starts it, and gives it the keys. The
    // other stays as it is.
    harness.click_on(&format!("pane:{}", ids[0]));
    harness.wait_for_window("the first runs, and has the keys", |window| {
        window.selected() == Some(&ids[0]) && !window.sessions[0].stopped
    });
    harness.wait_until("what it showed, then its program", |snapshot| {
        snapshot.row_text(0) == "one" && snapshot.row_text(1) == "one"
    });
    harness.act(|window, _, _| assert!(window.sessions[1].stopped));
    harness.press("x enter");
    harness.wait_until("the program answers", |snapshot| {
        snapshot.row_text(3) == "x"
    });
    harness.picture("one_started_side_by_side");
}

/// What git answers, in a repository.
fn git_says(directory: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(directory)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned()
}

/// A worktree `fix` of a repository `app`, made for a tab whose program
/// only waits: the repository, the worktree and the session.
fn a_worktree_with_a_tab(harness: &mut Harness) -> (std::path::PathBuf, String, SessionId) {
    let app = add_a_repository(harness, "app");
    harness.act(|window, w, cx| {
        let sh = ["sh", "-c", "printf two; cat"].map(str::to_owned);
        let create = CreateSession {
            cwd: window.worktrees[0].path.clone(),
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: "fix".to_owned(),
                base: String::new(),
            }),
            ..session_to_create(&sh)
        };
        window.start(create, None, w, cx);
    });
    harness.wait_for_window("the worktree has its tab", |window| {
        window.worktrees.len() == 2
            && window.sessions.len() == 2
            && window.selected() == Some(&window.sessions[1].id)
    });
    let (path, session) = harness
        .window
        .update(&mut harness.cx, |window, _, _| {
            let path = window.worktrees[1].path.clone();
            (path, window.sessions[1].id.clone())
        })
        .expect("window is open");
    (app, path, session)
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_that_is_ready_is_read_then_merged_and_removed_with_its_tabs() {
    let mut harness = Harness::start("printf one; cat");
    // Without room for its changes beside its terminal: one is seen, then the
    // other.
    harness.resize(900., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, path, session) = a_worktree_with_a_tab(&mut harness);
    let fix = Place::new("app", "fix");
    let button = format!("end:{}", place("app", "fix"));
    let has_button = |harness: &mut Harness| {
        harness.draw();
        let drawn = harness.window.update(&mut harness.cx, |window, _, _| {
            window.drawn.at(&button).is_some()
        });
        drawn.expect("window is open")
    };
    let work = std::path::PathBuf::from(&path);
    git(
        &work,
        &["commit", "--quiet", "--allow-empty", "--message", "work"],
    );
    let head = git_says(&work, &["rev-parse", "HEAD"]);
    // The user is elsewhere when the agent says that it is ready.
    harness.click_on(&place("app", ""));
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    client
        .mark_ready(&path, "the wheel scrolls", Some(session.clone()))
        .expect("it is ready");
    harness.wait_for_window("it is known to be ready", |window| {
        window.worktrees[1].readiness.is_some() && window.sessions[1].status == Status::Working
    });
    // Its turn is not over: nothing is offered yet.
    assert!(!has_button(&mut harness));
    let last_words = "The wheel scrolls the right way.";
    let end = AgentEvent::new(AgentEventKind::TurnEnded).detail(last_words);
    harness.report(&session, end);
    harness.wait_for_window("its last words are to be read", |window| {
        window.to_read(&fix) == Some(session.clone())
    });
    harness.picture("worktree_ready_to_read");

    // The button asks at once (ADR 0055): what its agent said is in the
    // question, with what leads to its changes and to its last words, which
    // are not read yet.
    let asked = Said::Ending {
        repository: "app".to_owned(),
        worktree: "fix".to_owned(),
        head: head.clone(),
        delete_branch: true,
    };
    assert!(harness.act_for(|window| !window.to_review(&fix)));
    harness.click_on(&button);
    harness.wait_for_window("it is asked", |window| window.said == Some(asked.clone()));
    harness.picture("worktree_ready_asked_unread");
    harness.click_on("changes:fix");
    harness.wait_for_window("its changes are shown", |window| {
        window.review().is_some() && window.place == fix && window.said.is_none()
    });
    harness.picture("worktree_ready_changes");
    harness.click_on(&button);
    harness.wait_for_window("it is asked", |window| window.said == Some(asked.clone()));
    harness.click_on("last-words:fix");
    harness.wait_for_window("its tab is shown", |window| {
        window.selected() == Some(&session) && window.said.is_none()
    });
    harness.draw();
    harness.wait_for_window("they are read", |window| {
        window.end_of(&fix) == Some(End::Ready) && window.to_read(&fix).is_none()
    });
    harness.picture("worktree_ready_read");

    // Now it asks without words to read, and Escape keeps everything.
    harness.click_on(&button);
    harness.wait_for_window("it is asked", |window| window.said == Some(asked.clone()));
    harness.picture("worktree_ready_asked");
    harness.press("escape");
    harness.wait_for_window("nothing is asked", |window| window.said.is_none());
    assert!(std::path::Path::new(&path).exists());

    // One more commit: it is asked about at once, at that commit.
    git(
        &work,
        &["commit", "--quiet", "--allow-empty", "--message", "more"],
    );
    let head = git_says(&work, &["rev-parse", "HEAD"]);
    client
        .mark_ready(&path, "the wheel scrolls", Some(session.clone()))
        .expect("it is ready");
    harness.wait_for_window("it is ready at that commit", |window| {
        window.worktrees[1].head == head && window.end_of(&fix) == Some(End::Ready)
    });
    let asked = Said::Ending {
        repository: "app".to_owned(),
        worktree: "fix".to_owned(),
        head: head.clone(),
        delete_branch: true,
    };

    // Above the terminal too. The agent is given something to do: the
    // question is taken back, and so is the button.
    harness.click_on("end-of-shown");
    harness.wait_for_window("it is asked", |window| window.said == Some(asked.clone()));
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.wait_for_window("it is asked no more", |window| window.said.is_none());
    assert!(!has_button(&mut harness));
    // It ends its turn and waits for its tests: it is still not the end.
    harness.report(
        &session,
        AgentEvent::new(AgentEventKind::TurnEnded)
            .background_tasks(1)
            .detail("in background: Run the tests"),
    );
    harness.wait_for_window("it waits for its tests", |window| {
        window
            .sessions
            .iter()
            .any(|known| known.background_tasks == 1)
    });
    assert!(!has_button(&mut harness));
    harness.picture("worktree_ready_in_background");
    // What it says next is on the screen: there is nothing to go and read.
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("the turn is over", |window| {
        window.sessions[1].status == Status::Done
    });
    harness.click_on(&button);
    harness.wait_for_window("it is asked", |window| window.said == Some(asked.clone()));
    // Its branch goes too, unless the box is unticked.
    let ticked = |window: &Workspace| match &window.said {
        Some(Said::Ending { delete_branch, .. }) => Some(*delete_branch),
        _ => None,
    };
    harness.press("space");
    harness.wait_for_window("the branch would stay", |window| {
        ticked(window) == Some(false)
    });
    harness.click_on("tick");
    harness.wait_for_window("it would go", |window| ticked(window) == Some(true));
    // One answer, and no box to tick though its program still runs.
    harness.press("enter");
    harness.wait_for_window("it is gone with its tab", |window| {
        window.worktrees.len() == 1
            && window.sessions.len() == 1
            && window.place == Place::new("app", "")
    });
    assert!(!work.exists());
    assert_eq!(git_says(&app, &["rev-parse", "main"]), head);
    // The branch is deleted last, once the worktree is gone.
    let deadline = Instant::now() + TIMEOUT;
    while !git_says(&app, &["branch", "--list", "fix"]).is_empty() {
        assert!(Instant::now() < deadline, "the branch was not deleted");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_that_was_merged_with_git_only_has_to_be_removed() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, path, session) = a_worktree_with_a_tab(&mut harness);
    let fix = Place::new("app", "fix");
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    git(std::path::Path::new(&path), &commit);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    client.mark_ready(&path, "", None).expect("it is ready");
    git(&app, &["merge", "--quiet", "fix"]);
    // Its agent ends its turn while nobody looks.
    harness.act(|window, w, cx| window.select_place(Place::new("app", ""), w, cx));
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it is known to be merged", |window| {
        window.end_of(&fix) == Some(End::Merged) && window.to_read(&fix).is_some()
    });
    harness.picture("worktree_merged_unread");
    // It is asked about at once all the same, and the words are not lost.
    harness.click_on(&format!("end:{}", place("app", "fix")));
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. })) && window.to_read(&fix).is_some()
    });
    harness.picture("worktree_merged_unread_asked");
    harness.press("escape");
    harness.act(|window, w, cx| window.visit(fix.clone(), w, cx));
    harness.wait_for_window("its words are read", |window| {
        window.end_of(&fix) == Some(End::Merged) && window.to_read(&fix).is_none()
    });
    harness.picture("worktree_merged");

    // A file is in the way: nothing goes, and the reason is said.
    let notes = std::path::Path::new(&path).join("notes");
    harness.click_on("end-of-shown");
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    std::fs::write(&notes, "to do").expect("write a file");
    harness.press("enter");
    harness.wait_for_window("the refusal is said", |window| {
        matches!(&window.said, Some(Said::Refusal { why, .. }) if why.contains("not committed"))
    });
    assert!(notes.exists());
    harness.press("escape");
    // Nor is it proposed again while the file is there.
    harness.wait_for_window("it is not proposed", |window| window.end_of(&fix).is_none());
    std::fs::remove_file(&notes).expect("delete it");
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("it is merged again", |window| {
        window.end_of(&fix) == Some(End::Merged)
    });
    harness.click_on("end-of-shown");
    harness.press("enter");
    harness.wait_for_window("it is gone with its tab", |window| {
        window.worktrees.len() == 1 && window.sessions.len() == 1
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_tabs_of_a_worktree_an_agent_removed_are_closed_from_its_line() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, path, session) = a_worktree_with_a_tab(&mut harness);
    let fix = Place::new("app", "fix");
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.wait_for_window("the agent works", |window| {
        window.sessions[1].status == Status::Working
    });
    git(&app, &["worktree", "remove", "--force", &path]);
    // Nothing tells of it until the turn is over.
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it is noticed", |window| {
        window.worktrees.len() == 1 && window.end_of(&fix) == Some(End::Removed)
    });
    harness.click_on(&format!("end:{}", place("app", "fix")));
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    harness.picture("worktree_removed_asked");
    harness.click_on("agree");
    harness.wait_for_window("its tab is closed", |window| {
        window.sessions.len() == 1 && window.place == Place::new("app", "")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn nothing_around_a_terminal_stays_in_the_theme_before() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.resize(1000., 500.);
    let first = harness.tab(0);
    harness.start_session("printf two; read -r _");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    harness.act(|window, _, cx| window.switch_theme(cx));
    // The other tab was hidden meanwhile: its first frame can still be in
    // the colors of before, but then all of it is.
    harness.click_on(&first);
    let shown = harness.render("tab_after_the_theme_changed");
    let (x, y) = shown.at(0., 0.);
    let around = shown.image.get_pixel(x - 4, y + 40).0;
    let (x, y) = shown.at(40.5, 5.5);
    let inside = shown.image.get_pixel(x, y).0;
    assert_eq!(around, inside);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_opens_as_the_one_before_was_left() {
    let mut harness = Harness::start("printf one; read -r _");
    let file = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(file.clone(), cx));
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.resize(1000., 500.);
    let first = harness.act_for(|window| window.selected().cloned().expect("a session"));
    harness.start_session("printf two; read -r _");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    let second = harness.act_for(|window| window.selected().cloned().expect("a session"));
    // The two of them share the screen, and the older one is looked at.
    harness.drag_tab(&first, "shown", (0.05, 0.5));
    harness.wait_for_window("both share the screen", |window| window.panes().len() == 2);
    let shared = harness.act_for(|window| window.pages.clone());
    assert_eq!(shared.kept().len(), 1);
    assert!(
        shared
            .page_of(&first)
            .is_some_and(|page| page.holds(&second))
    );
    harness.act(|window, w, cx| window.select(first.clone(), w, cx));
    harness.draw();
    let deadline = Instant::now() + TIMEOUT;
    let kept = |cx: &mut HeadlessAppContext| cx.update(|cx| left::kept(cx));
    while kept(&mut harness.cx).session.as_ref() != Some(&first) {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }

    // Not the session that was started last, as when nothing was kept.
    harness.reopen_window();
    harness.resize(1000., 500.);
    let (selected, pages) =
        harness.act_for(|window| (window.selected().cloned(), window.pages.clone()));
    assert_eq!(selected.as_ref(), Some(&first));
    assert_eq!(pages, shared);

    // What is asked for on the command line goes before.
    harness.reopen_window_with(&Options {
        session: Some(second.to_string()),
        ..Options::default()
    });
    let selected = harness.act_for(|window| window.selected().cloned());
    assert_eq!(selected.as_ref(), Some(&second));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_window_has_the_buttons_that_were_chosen() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.resize(1100., 700.);
    let buttons = ["minimize-window", "maximize-window", "close-window"];
    let shown = |harness: &mut Harness| {
        harness.draw();
        buttons.map(|button| harness.act_for(|window| window.drawn.at(button).is_some()))
    };
    // The desktop draws them.
    assert_eq!(shown(&mut harness), [false; 3]);

    harness.click_on("settings");
    harness.wait_for_window("the settings are shown", |window| window.in_settings);
    harness.click_on("frame:1");
    // As a desktop answers.
    harness.leave_the_frame_to_the_window();
    assert_eq!(shown(&mut harness), [true; 3]);
    harness.wait_for_marble();
    harness.picture("settings_own_buttons");

    harness.click_on("frame:2");
    assert_eq!(shown(&mut harness), [false; 3]);
    harness.click_on("animations");
    harness.act(|_, _, cx| {
        let settings = settings::current(cx);
        assert_eq!(settings.frame, Frame::Bare);
        assert!(!settings.animations);
    });
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_for_marble();
    harness.picture("settings_no_buttons_in_the_dark");

    // A desktop that draws nothing leaves the window with what closes it.
    harness.click_on("frame:0");
    assert_eq!(shown(&mut harness), [true; 3]);
    harness.press("escape");
    harness.wait_for_window("the terminal is back", |window| !window.in_settings);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn too_many_tabs_scroll_and_the_one_that_is_shown_is_seen() {
    let mut harness = Harness::start("printf one; read -r _");
    harness.wait_until("the session", |snapshot| snapshot.row_text(0) == "one");
    harness.resize(600., 640.);
    harness.leave_the_frame_to_the_window();
    for count in 2..=9 {
        harness.press("ctrl-shift-t");
        harness.wait_for_window("another tab", |window| {
            window.sessions.len() == count
                && window.selected() == Some(&window.sessions[count - 1].id)
        });
    }
    let seen = |harness: &mut Harness, name: &str| {
        harness.draw();
        harness.draw();
        harness.wait_for_marble();
        harness.picture(name);
        let shown = harness.act_for(|window| window.selected().cloned().expect("a tab"));
        let tab = harness.part(&format!("tab:{shown}"));
        let (list, new) = (harness.part("list-edge"), harness.part("new-tab"));
        assert!(
            tab.left() > list.left() && tab.right() <= new.left(),
            "{tab:?} {new:?}"
        );
        assert!(harness.part("close-window").right() <= px(600.));
    };
    seen(&mut harness, "many_tabs_the_last");
    // The first comes after the last.
    harness.press("ctrl-tab");
    harness.wait_for_window("the first tab", |window| {
        window.selected() == Some(&window.sessions[0].id)
    });
    seen(&mut harness, "many_tabs_the_first");

    // The last one is still seen once the window gets narrower.
    harness.press("ctrl-shift-tab");
    harness.wait_for_window("the last tab", |window| {
        window.selected() == Some(&window.sessions[8].id)
    });
    harness.resize(1100., 640.);
    harness.resize(600., 640.);
    seen(&mut harness, "many_tabs_in_a_narrower_window");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_folded_list_stacks_the_worktrees_under_their_repository() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 800.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let gypaete = add_a_repository(&mut harness, "gypaete");
    let app = add_a_repository(&mut harness, "app");
    add_a_worktree(&mut harness, &app, "fix");
    let names = ["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9"];
    for name in names {
        add_a_worktree(&mut harness, &gypaete, name);
    }
    let show = |harness: &mut Harness, repository: &str| {
        harness.click_on(&place(repository, ""));
        harness.wait_for_window("the repository is shown", |window| {
            window.place == Place::new(repository, "")
        });
        harness.draw();
    };
    let stacked = |harness: &mut Harness| {
        harness.draw();
        harness.act_for(|window| {
            let drawn = |name: &&&str| window.drawn.at(&place("gypaete", name)).is_some();
            let count = names.iter().filter(drawn).count();
            (count, window.drawn.at("more-places").is_some())
        })
    };
    // The room the lines are given is the one there is.
    let check_the_room = |harness: &mut Harness| {
        harness.draw();
        let rooms = harness
            .window
            .update(&mut harness.cx, |window, w, cx| {
                window.rooms_when_folded(w, cx)
            })
            .expect("window is open");
        let (counted, drawn) = rooms;
        assert!((counted - drawn).abs() < px(1.), "{counted:?} {drawn:?}");
    };
    harness.click_on("eye");
    harness.wait_for_window("the list is folded", |window| window.panel.folded);

    // The repository that is open has all of its worktrees, two by two, in
    // squares that are smaller than the one of the main working tree.
    show(&mut harness, "gypaete");
    harness.wait_for_marble();
    harness.picture("folded_list_stacked");
    check_the_room(&mut harness);
    assert_eq!(stacked(&mut harness), (10, false));
    let main = harness.part(&place("gypaete", ""));
    let [first, second, third] =
        ["t0", "t1", "t2"].map(|name| harness.part(&place("gypaete", name)));
    assert_eq!(first.size.width, first.size.height);
    assert_eq!(main.size.width, main.size.height);
    assert!(first.size.width < main.size.width && main.bottom() <= first.top());
    assert!(first.top() == second.top() && first.right() < second.left());
    // Their edges are those of the main working tree.
    assert_eq!((first.left(), second.right()), (main.left(), main.right()));
    assert!(third.left() == first.left() && first.bottom() < third.top());

    // Another one is: seven, and how many are left out.
    show(&mut harness, "app");
    harness.picture("folded_list_of_another_repository");
    assert_eq!(stacked(&mut harness), (7, true));
    // The name is in the middle of its marks.
    let main = harness.part(&place("gypaete", ""));
    let more = harness.part("more-places");
    let name = harness.part("repository:gypaete");
    let middle = (main.top() + more.bottom()) / 2.;
    assert!(
        (name.center().y - middle).abs() < px(2.),
        "{name:?} {middle:?}"
    );

    // In a low window it gives way to the others, and has two thirds of the
    // list at most when it is open.
    harness.resize(1000., 400.);
    check_the_room(&mut harness);
    assert!(stacked(&mut harness).0 < 7);
    show(&mut harness, "gypaete");
    harness.wait_for_marble();
    harness.picture("folded_list_in_a_low_window");
    let (count, is_more) = stacked(&mut harness);
    assert!(is_more && count >= 7, "{count}");
    harness.resize(1000., 340.);
    check_the_room(&mut harness);
    harness.resize(1000., 800.);
    show(&mut harness, "app");
    harness.click_on("more-places");
    harness.wait_for_window("the list is wide", |window| !window.panel.folded);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repository_is_dragged_to_the_place_of_another() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let one = add_a_repository(&mut harness, "one");
    for name in ["two", "three"] {
        add_a_repository(&mut harness, name);
    }
    add_a_worktree(&mut harness, &one, "fix");
    let order = |window: &Workspace| -> String {
        let rows = window.rows();
        let names = rows.iter().filter_map(|row| match row {
            Row::Repository { name, .. } => Some(name.as_str()),
            _ => None,
        });
        names.collect::<Vec<_>>().join(" ")
    };
    let shown = |harness: &mut Harness| harness.act_for(order);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let kept = || -> String {
        let listed = client.list_repositories();
        let names = listed.expect("they are listed").into_iter();
        names.map(|known| known.name).collect::<Vec<_>>().join(" ")
    };
    // The daemon is told, and then the window asks it again.
    let wait_until_kept = |harness: &mut Harness, wanted: &str| {
        let started = std::time::Instant::now();
        while kept() != wanted {
            assert!(started.elapsed() < Duration::from_secs(10), "{wanted}");
            std::thread::sleep(Duration::from_millis(5));
        }
        harness.wait_for_window("the order is that of the daemon", |window| {
            order(window) == wanted
        });
    };
    let drag = |harness: &mut Harness, name: &str, onto: &str, picture: &str| {
        let from = harness.middle_of_part(&format!("repository:{name}"));
        let to = harness.middle_of_part(onto);
        harness.hold(from, to);
        harness.picture(picture);
        harness.release_button_at(to);
        harness.draw();
    };
    assert_eq!(shown(&mut harness), "one two three");
    harness.wait_for_marble();

    // Up, by its name, over a line of the other one: it goes above it. The
    // list has the new order at once.
    drag(
        &mut harness,
        "three",
        &place("one", "fix"),
        "repository_dragged_up",
    );
    assert_eq!(shown(&mut harness), "three one two");
    wait_until_kept(&mut harness, "three one two");
    // Down, it goes under all the worktrees of the other one.
    drag(
        &mut harness,
        "three",
        "repository:one",
        "repository_dragged_down",
    );
    assert_eq!(shown(&mut harness), "one three two");
    wait_until_kept(&mut harness, "one three two");
    // Under the list it is the last, and above it the first.
    drag(
        &mut harness,
        "one",
        "under-the-list",
        "repository_dragged_last",
    );
    wait_until_kept(&mut harness, "three two one");
    drag(
        &mut harness,
        "two",
        &place("", ""),
        "repository_dragged_first",
    );
    wait_until_kept(&mut harness, "two three one");

    // On itself, or let go outside of the list, it stays where it is.
    drag(
        &mut harness,
        "one",
        &place("one", "fix"),
        "repository_on_itself",
    );
    assert_eq!(shown(&mut harness), "two three one");
    let from = harness.middle_of_part("repository:one");
    let over = harness.middle_of_part("repository:two");
    harness.hold(from, over);
    let outside = harness.middle_of_part("shown");
    harness.drag_to(outside);
    harness.release_button_at(outside);
    harness.draw();
    assert_eq!(shown(&mut harness), "two three one");

    // The folded list does the same, and a click on a name is still one.
    harness.click_on("eye");
    harness.wait_for_window("the list is folded", |window| window.panel.folded);
    drag(
        &mut harness,
        "one",
        "repository:two",
        "repository_dragged_folded",
    );
    assert_eq!(shown(&mut harness), "one two three");
    wait_until_kept(&mut harness, "one two three");
    harness.click_on("repository:three");
    harness.wait_for_window("the repository is shown", |window| {
        window.place == Place::new("three", "")
    });

    // The next window has the order.
    harness.reopen_window();
    harness.wait_for_window("the next window lists them", |window| {
        order(window) == "one two three"
    });
}

/// Adds a worktree to a repository with git, and waits for its line.
fn add_a_worktree(harness: &mut Harness, app: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = app.with_file_name(name);
    let directory = path.to_string_lossy();
    git(app, &["worktree", "add", "--quiet", "-b", name, &directory]);
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("the worktree is listed", |window| {
        window
            .worktrees
            .iter()
            .any(|worktree| worktree.name == name)
    });
    path
}

/// Asks for the removal of a worktree of `app`, and agrees.
fn remove_a_worktree(harness: &mut Harness, name: &str) {
    let remove = Action::RemoveWorktree {
        repository: "app".to_owned(),
        worktree: name.to_owned(),
    };
    harness.act(|window, w, cx| window.choose(remove, w, cx));
    harness.draw();
    harness.press("enter");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_bird_is_whole_at_every_zoom() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.act(|window, _, _| window.leave_nothing_to_chance(1, 1));
    let app = add_a_repository(&mut harness, "app");
    add_a_worktree(&mut harness, &app, "old");
    remove_a_worktree(&mut harness, "old");
    harness.wait_for_window("its line falls", |window| {
        window.has_bones() && window.worktrees.len() == 1
    });

    // One moment of it, at several zooms: there is as much of the bird in
    // each as its size says. With gaps between its parts, there is less.
    let bird = |harness: &mut Harness, percent: u16| {
        gallery::zoom_to(harness, percent);
        let image = harness.picture(&format!("bones_at_{percent}"));
        // Its wings, its breast and its legs.
        let colors =
            [0x45_3b_4a, 0x2f_26_34, 0xea_c5_92, 0xcf_7a_3d, 0xe3_9a_58].map(Rgb::from_hex);
        let is_of_it = |pixel: &&image::Rgba<u8>| {
            let [red, green, blue, _] = pixel.0;
            colors.iter().any(|of| {
                let far = [
                    red.abs_diff(of.r),
                    green.abs_diff(of.g),
                    blue.abs_diff(of.b),
                ];
                far.iter().all(|far| *far <= 1)
            })
        };
        image.pixels().filter(is_of_it).count() as f32
    };
    let mut whole = 0.;
    for _ in 0..60 {
        harness.cx.advance_clock(Duration::from_millis(250));
        whole = bird(&mut harness, 100);
        if whole > 400. {
            break;
        }
    }
    assert!(whole > 400., "the bird is there: {whole}");
    for percent in [110, 150, 200] {
        let zoom = f32::from(percent) / 100.;
        let share = bird(&mut harness, percent) / (whole * zoom * zoom);
        assert!((0.93..1.07).contains(&share), "{share} at {percent}%");
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_line_of_a_worktree_that_is_removed_falls_and_is_eaten() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let old = add_a_worktree(&mut harness, &app, "old");
    add_a_worktree(&mut harness, &app, "other");
    harness.wait_for_marble();
    let list = |harness: &mut Harness| {
        let image = harness.picture("list_of_bones");
        let (wide, high) = (image.width() * 28 / 100, image.height());
        image::imageops::crop_imm(&image, 0, 0, wide, high).to_image()
    };

    // It is not removed: nothing falls.
    std::fs::write(old.join("notes"), "to do").expect("write a file");
    remove_a_worktree(&mut harness, "old");
    harness.wait_for_window("the refusal is said", |window| {
        matches!(window.said, Some(Said::Refusal { .. }))
    });
    harness.act(|window, _, _| assert!(!window.has_bones() && !window.is_turning()));
    std::fs::remove_file(old.join("notes")).expect("delete it");
    harness.press("escape");

    // It is: its line falls once it left the list, and the window is drawn
    // again meanwhile.
    remove_a_worktree(&mut harness, "old");
    harness.wait_for_window("its line falls", |window| {
        window.has_bones() && window.worktrees.len() == 2
    });
    harness.act(|window, _, _| assert!(window.is_turning()));
    let mut before = list(&mut harness);
    let mut moved = 0;
    for step in 0..36 {
        harness.cx.advance_clock(Duration::from_millis(250));
        harness.draw();
        let image = harness.picture(&format!("bones_{step:02}"));
        assert!(image.width() > 0);
        let after = list(&mut harness);
        moved += u32::from(after != before);
        before = after;
    }
    assert!(moved > 20, "{moved}");

    // What is under it is still there to be clicked on, and a second line
    // falls while the bird is there.
    harness.click_on("under-the-list");
    harness.click_on(&place("app", ""));
    harness.wait_for_window("the repository is shown", |window| {
        window.place == Place::new("app", "")
    });
    remove_a_worktree(&mut harness, "other");
    harness.wait_for_window("it is removed too", |window| window.worktrees.len() == 1);
    harness.cx.advance_clock(Duration::from_millis(1500));
    harness.draw();
    harness.picture("bones_of_two");
    harness.act(|window, _, _| assert!(window.has_bones()));

    // Then all of it is over, and nothing is drawn again.
    harness.cx.advance_clock(Duration::from_secs(120));
    harness.draw();
    harness.draw();
    harness.act(|window, _, _| assert!(!window.has_bones() && !window.is_turning()));
    let after = list(&mut harness);
    harness.cx.advance_clock(Duration::from_secs(1));
    harness.draw();
    assert!(list(&mut harness) == after);

    // Without animations a scene stops, and none starts.
    for name in ["three", "four"] {
        add_a_worktree(&mut harness, &app, name);
    }
    remove_a_worktree(&mut harness, "three");
    harness.wait_for_window("its line falls", |window| window.has_bones());
    harness.act(|window, w, cx| window.set(|settings| settings.animations = false, w, cx));
    harness.draw();
    harness.act(|window, _, _| assert!(!window.has_bones()));
    remove_a_worktree(&mut harness, "four");
    harness.wait_for_window("it is removed", |window| window.worktrees.len() == 1);
    harness.draw();
    harness.act(|window, _, _| assert!(!window.has_bones()));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_line_falls_in_a_folded_list_and_not_where_there_is_no_room() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    for name in [
        "eight", "five", "four", "nine", "one", "seven", "six", "ten", "three", "two",
    ] {
        add_a_worktree(&mut harness, &app, name);
    }
    harness.click_on("eye");
    harness.wait_for_marble();
    // One there is no room for falls from the cell that counts them.
    let is_drawn = |window: &Workspace, name| window.drawn.at(&place("app", name)).is_some();
    harness.act(|window, _, _| assert!(is_drawn(window, "one") && !is_drawn(window, "two")));
    remove_a_worktree(&mut harness, "two");
    harness.wait_for_window("it falls", |window| window.has_bones());
    harness.cx.advance_clock(Duration::from_secs(120));
    harness.draw();
    remove_a_worktree(&mut harness, "one");
    harness.wait_for_window("it falls", |window| window.has_bones());
    for step in 0..30 {
        harness.cx.advance_clock(Duration::from_millis(250));
        harness.draw();
        harness.picture(&format!("bones_folded_{step:02}"));
    }
    harness.act(|window, _, _| assert!(window.has_bones()));

    // The bones are not where they were once the list is wide again.
    harness.click_on("eye");
    harness.draw();
    harness.act(|window, _, _| assert!(!window.has_bones()));

    // A low window has room for the bird, and a very low one has not.
    harness.resize(1000., 200.);
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.wait_for_marble();
    remove_a_worktree(&mut harness, "four");
    harness.wait_for_window("it falls", |window| window.has_bones());
    for step in 0..12 {
        harness.cx.advance_clock(Duration::from_millis(500));
        harness.draw();
        harness.picture(&format!("bones_low_{step:02}"));
    }
    harness.cx.advance_clock(Duration::from_secs(120));
    harness.resize(1000., 80.);
    remove_a_worktree(&mut harness, "three");
    harness.wait_for_window("it is removed", |window| window.worktrees.len() == 7);
    harness.draw();
    harness.act(|window, _, _| assert!(!window.has_bones()));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_eye_looks_harder_under_the_pointer_and_blinks_when_clicked_on() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.wait_for_marble();
    let bounds = harness.part("eye");
    // The eye alone, and as large as it takes to be looked at.
    let eye = |harness: &mut Harness, name: &str| {
        let image = harness.picture("window_with_an_eye");
        let scale = image.width() as f32 / 1000.;
        let at = |length: Pixels| (length.as_f32() * scale) as u32;
        let (side, left, top) = (at(bounds.size.width), at(bounds.left()), at(bounds.top()));
        let eye = image::imageops::crop_imm(&image, left, top, side, side).to_image();
        if let Some(directory) = std::env::var_os("GYPAETE_SCREENSHOT_DIR") {
            let nearest = image::imageops::FilterType::Nearest;
            image::imageops::resize(&eye, side * 6, side * 6, nearest)
                .save(std::path::Path::new(&directory).join(format!("eye_{name}.png")))
                .expect("the eye is saved");
        }
        eye
    };
    let point_at = |harness: &mut Harness, position| {
        harness.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        harness.draw();
    };
    let later = |harness: &mut Harness, milliseconds| {
        harness
            .cx
            .advance_clock(Duration::from_millis(milliseconds));
        harness.draw();
    };
    // Whether the window asked for its next frame.
    let asks = |harness: &mut Harness| {
        harness
            .cx
            .update_window(harness.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx) > 0
            })
            .expect("window is open")
    };
    asks(&mut harness);
    harness.draw();
    let at_rest = eye(&mut harness, "at_rest");
    assert!(!asks(&mut harness));

    point_at(&mut harness, bounds.center());
    assert!(asks(&mut harness));
    later(&mut harness, 40);
    let coming = eye(&mut harness, "hover_1");
    later(&mut harness, 200);
    let harder = eye(&mut harness, "hover_2");
    assert!(coming != at_rest && harder != coming);
    // It stays so, and nothing is drawn for it.
    asks(&mut harness);
    later(&mut harness, 1000);
    assert!(!asks(&mut harness));
    assert!(eye(&mut harness, "hover_3") == harder);

    // It closes where it is, while the list folds, and opens again.
    harness.click_at(bounds.center());
    harness.draw();
    harness.act(|window, _, _| assert!(window.panel.folded));
    assert!(asks(&mut harness));
    for step in 1..=12 {
        later(&mut harness, 40);
        let blinks = eye(&mut harness, &format!("click_{step:02}"));
        assert_eq!(blinks != harder, step < 12, "{step}");
    }
    asks(&mut harness);
    later(&mut harness, 1000);
    assert!(!asks(&mut harness));

    // The pointer leaves: it is as it was.
    point_at(&mut harness, NOTHING);
    assert!(asks(&mut harness));
    for step in 1..=3 {
        later(&mut harness, 80);
        let going = eye(&mut harness, &format!("leaves_{step}"));
        assert!(going != at_rest && going != harder);
    }
    later(&mut harness, 200);
    assert!(eye(&mut harness, "after") == at_rest);
    asks(&mut harness);
    harness.draw();
    assert!(!asks(&mut harness));

    // Without animations it does nothing.
    harness.act(|window, w, cx| window.set(|settings| settings.animations = false, w, cx));
    point_at(&mut harness, bounds.center());
    harness.click_at(bounds.center());
    later(&mut harness, 100);
    harness.act(|window, _, _| assert!(!window.panel.folded));
    assert!(!asks(&mut harness));
    assert!(eye(&mut harness, "without_animations") == at_rest);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_is_dragged_to_the_place_of_another_of_its_repository() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let site = add_a_repository(&mut harness, "site");
    // Git lists them in the order of their names, and a new one goes last.
    for name in ["tarn", "fix", "moss"] {
        add_a_worktree(&mut harness, &app, name);
    }
    add_a_worktree(&mut harness, &site, "other");
    let order = |window: &Workspace| -> String {
        let places = crate::places::places(&window.rows());
        let of_app = places.iter().filter(|place| place.repository == "app");
        let names = of_app.map(|place| match place.worktree.as_str() {
            "" => "app",
            name => name,
        });
        names.collect::<Vec<_>>().join(" ")
    };
    let shown = |harness: &mut Harness| harness.act_for(order);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let wait_until_kept = |harness: &mut Harness, wanted: &str| {
        let kept = || -> String {
            let listed = client.list_worktrees("app").expect("they are listed");
            let names = listed.into_iter().skip(1).map(|worktree| worktree.name);
            format!("app {}", names.collect::<Vec<_>>().join(" "))
        };
        let started = std::time::Instant::now();
        while kept() != wanted {
            assert!(started.elapsed() < Duration::from_secs(10), "{wanted}");
            std::thread::sleep(Duration::from_millis(5));
        }
        harness.wait_for_window("the order is that of the daemon", |window| {
            order(window) == wanted
        });
    };
    let drag = |harness: &mut Harness, name: &str, onto: &str, picture: &str| {
        let from = harness.middle_of_part(&place("app", name));
        let to = harness.middle_of_part(onto);
        harness.hold(from, to);
        harness.picture(picture);
        harness.release_button_at(to);
        harness.draw();
    };
    wait_until_kept(&mut harness, "app tarn fix moss");
    harness.wait_for_marble();
    let there = harness.act_for(|window| window.place.clone());

    // Up, and the list has the new order at once.
    drag(
        &mut harness,
        "moss",
        &place("app", "tarn"),
        "worktree_dragged_up",
    );
    assert_eq!(shown(&mut harness), "app moss tarn fix");
    wait_until_kept(&mut harness, "app moss tarn fix");
    // Down, under the other one.
    drag(
        &mut harness,
        "moss",
        &place("app", "tarn"),
        "worktree_dragged_down",
    );
    assert_eq!(shown(&mut harness), "app tarn moss fix");
    wait_until_kept(&mut harness, "app tarn moss fix");
    // The main working tree stays the first.
    drag(
        &mut harness,
        "fix",
        &place("app", ""),
        "worktree_dragged_first",
    );
    wait_until_kept(&mut harness, "app fix tarn moss");

    // There is no place for it in another repository, nor outside of the
    // list, and the main working tree is not dragged.
    let onto = place("site", "other");
    drag(
        &mut harness,
        "fix",
        &onto,
        "worktree_over_another_repository",
    );
    drag(&mut harness, "fix", "shown", "worktree_out_of_the_list");
    let onto = place("app", "moss");
    drag(&mut harness, "", &onto, "main_working_tree_held");
    assert_eq!(shown(&mut harness), "app fix tarn moss");
    // Nothing of this was a click.
    assert_eq!(harness.act_for(|window| window.place.clone()), there);

    // A click is one, also when the pointer moves a little during it, and
    // so is a right click.
    for (name, wobble) in [("tarn", px(0.)), ("moss", px(4.))] {
        let at = harness.middle_of_part(&place("app", name));
        harness.press_button_at(at);
        harness.draw();
        if wobble > px(0.) {
            harness.drag_to(at + point(wobble, px(1.)));
        }
        harness.release_button_at(at + point(wobble, px(1.)));
        harness.draw();
        harness.wait_for_window("the worktree is shown", |window| {
            window.place == Place::new("app", name)
        });
    }
    harness.right_click_on(&place("app", "tarn"));
    harness.wait_for_window("its menu is open", |window| window.menu.is_some());
    harness.press("escape");
    harness.wait_for_window("its menu is closed", |window| window.menu.is_none());
    // Let go where it was after it was over another one, it is no click.
    let (from, over) = (
        harness.middle_of_part(&place("app", "fix")),
        harness.middle_of_part(&place("app", "tarn")),
    );
    harness.hold(from, over);
    harness.drag_to(from);
    harness.release_button_at(from);
    harness.draw();
    assert_eq!(shown(&mut harness), "app fix tarn moss");
    assert!(harness.act_for(|window| window.place == Place::new("app", "moss")));

    // The folded list does the same, from square to square.
    harness.click_on("eye");
    harness.wait_for_window("the list is folded", |window| window.panel.folded);
    drag(
        &mut harness,
        "moss",
        &place("app", "tarn"),
        "worktree_dragged_folded_up",
    );
    assert_eq!(shown(&mut harness), "app fix moss tarn");
    wait_until_kept(&mut harness, "app fix moss tarn");
    drag(
        &mut harness,
        "fix",
        &place("app", "moss"),
        "worktree_dragged_folded_down",
    );
    wait_until_kept(&mut harness, "app moss fix tarn");
    harness.click_on(&place("app", "tarn"));
    harness.wait_for_window("the worktree is shown", |window| {
        window.place == Place::new("app", "tarn")
    });

    // Onto what there is no room for, it goes after all of them.
    let of_site = |window: &Workspace| -> Vec<String> {
        let names = crate::places::attached(&window.worktrees, "site");
        names.into_iter().map(str::to_owned).collect()
    };
    for number in 1..=9 {
        add_a_worktree(&mut harness, &site, &format!("site-{number}"));
    }
    let (from, to) = (
        harness.middle_of_part(&place("site", "other")),
        harness.middle_of_part("more-places"),
    );
    harness.hold(from, to);
    harness.picture("worktree_dragged_folded_last");
    harness.release_button_at(to);
    harness.draw();
    let names = harness.act_for(of_site);
    assert_eq!((names.len(), names[0].as_str()), (10, "site-1"));
    assert_eq!(names[9], "other");

    // A new one goes last, and the next window has the order.
    add_a_worktree(&mut harness, &app, "alder");
    wait_until_kept(&mut harness, "app moss fix tarn alder");
    harness.reopen_window();
    harness.wait_for_window("the next window lists them", |window| {
        order(window) == "app moss fix tarn alder"
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_zoom_makes_the_terminal_larger_and_tells_its_program() {
    let mut harness = Harness::start("while read -r _; do stty size; done");
    harness.draw();
    let before = harness.screen().size;
    let told = |harness: &mut Harness| {
        let size = harness.screen().size;
        harness.press("enter");
        harness.wait_until("the program was told", |screen| {
            screen
                .text()
                .contains(&format!("{} {}", size.rows, size.cols))
        });
        size
    };
    // 110, 125, 150: on the layouts where plus is under Shift, the
    // platform says plus; equals is on the same key.
    harness.press("ctrl-+ ctrl-= ctrl-add");
    harness.wait_until("larger cells", |screen| {
        screen.size.cols < before.cols && screen.size.rows < before.rows
    });
    let larger = told(&mut harness);
    assert_eq!(
        harness.cx.update(|cx| settings::current(cx).zoom),
        zoom::Zoom::percent(150)
    );
    // Control with Shift and minus is underscore, for the program.
    harness.press("ctrl-_");
    harness.draw();
    assert_eq!(harness.screen().size, larger);
    // The wheel with Control held zooms, wherever the pointer is.
    let position = harness.middle_of(2, 1);
    for _ in 0..3 {
        harness.dispatch(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0., -1.)),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            ..ScrollEvent::default()
        }));
        harness.draw();
    }
    harness.wait_until("the size of before", |screen| screen.size == before);
    assert_eq!(harness.screen().display_offset, 0, "it did not scroll");
    harness.press("ctrl-subtract");
    harness.wait_until("smaller cells", |screen| screen.size.cols > before.cols);
    told(&mut harness);
    harness.press("ctrl-0");
    harness.wait_until("the size of before", |screen| screen.size == before);
}
