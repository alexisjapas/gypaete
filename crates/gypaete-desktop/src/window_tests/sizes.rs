//! Whose size a session has when several windows show it (ADR 0068): that of
//! the one the user acts in, and the others show it whole.

use gypaete_client::RemoteTerminal;
use gypaete_term::GridSize;

use super::*;

/// Prints a mark in the four corners of the terminal, again each time its
/// size changes, and then what it is sent.
const CORNERS: &str = concat!(
    r"draw() { set -- $(stty size); printf '\033[2J\033[Htop %sx%s\033[%s;1Hbottom\033[%s;%sHX\033[3;1H' ",
    r#""$2" "$1" "$1" "$1" "$2"; }; "#,
    r"trap draw WINCH; draw; while :; do sleep 60 & wait $!; kill $! 2>/dev/null; done"
);

/// Another window on the session, which is at another computer for all it
/// knows of it.
struct Elsewhere {
    terminal: RemoteTerminal,
    _client: Client,
}

impl Elsewhere {
    fn on(harness: &Harness, session: &SessionId, size: GridSize) -> Self {
        let socket = harness.connector.runtime_dir.daemon_socket();
        let client = Client::connect(&socket, "test laptop", |_| {}).expect("connect");
        let terminal = client.attach(session, |_| {}).expect("attach");
        terminal.resize(size, (9, 18));
        Self {
            terminal,
            _client: client,
        }
    }
}

fn selected(harness: &mut Harness) -> SessionId {
    harness
        .act_for(|window| window.selected().cloned())
        .expect("a session is shown")
}

/// The size the session shown has here: that of a window that is alone.
fn own_size(harness: &mut Harness) -> GridSize {
    harness.draw();
    harness.draw();
    let view = harness.view();
    let grid = harness.cx.update(|cx| view.read(cx).room());
    grid.expect("the terminal was laid out")
}

fn wait_for_size(harness: &mut Harness, what: &str, size: GridSize) {
    let top = format!("top {}x{}", size.cols, size.rows);
    harness.wait_until(what, |snapshot| {
        snapshot.size == size
            && snapshot.row_text(0) == top
            && snapshot.row_text(size.rows - 1).starts_with("bottom")
    });
}

fn is_away(harness: &mut Harness) -> bool {
    harness.draw();
    let view = harness.view();
    harness.cx.update(|cx| view.read(cx).away)
}

/// Where the last cell of what is drawn ends, in the window.
fn end_of_the_grid(harness: &mut Harness) -> (f32, f32) {
    harness.draw();
    let view = harness.view();
    let layout = harness.cx.update(|cx| view.read(cx).layout);
    let layout = layout.expect("a frame was drawn");
    let end = point(
        layout.origin.x + layout.cell.width * f32::from(layout.size.cols),
        layout.origin.y + layout.cell.height * f32::from(layout.size.rows),
    );
    (end.x.as_f32(), end.y.as_f32())
}

/// Waits until the window was told that a session it may not show has this
/// size.
fn wait_until_told(harness: &mut Harness, session: &SessionId, size: GridSize) {
    harness.wait_for_window("the session has the size of the other window", |window| {
        let mut known = window.sessions.iter();
        known.any(|known| known.id == *session && known.size == size)
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_session_used_from_another_window_is_shown_whole_until_it_is_used_here() {
    let mut harness = Harness::start(CORNERS);
    harness.resize(900., 500.);
    let own = own_size(&mut harness);
    wait_for_size(&mut harness, "the size of the window", own);
    assert!(!is_away(&mut harness));
    let session = selected(&mut harness);

    // More room there than here: it is all here, in smaller characters.
    let large = GridSize::new(own.cols + 60, own.rows + 25);
    let other = Elsewhere::on(&harness, &session, large);
    wait_for_size(&mut harness, "the size of the other window", large);
    assert!(is_away(&mut harness));
    let (right, bottom) = end_of_the_grid(&mut harness);
    assert!(right <= 900. && bottom <= 500., "cut at {right}, {bottom}");
    harness.picture("away_larger");

    // The pointer that moves and a window that changes take nothing.
    harness.move_pointer(4, 4, false);
    harness.resize(940., 520.);
    assert!(is_away(&mut harness));
    assert_eq!(harness.screen().size, large);

    // A key does.
    harness.press("a");
    let own = own_size(&mut harness);
    wait_for_size(&mut harness, "the size of this window again", own);
    assert!(!is_away(&mut harness));

    // Less room there: it is as large as ever here, with nothing around.
    let small = GridSize::new(40, 10);
    other.terminal.take();
    other.terminal.resize(small, (9, 18));
    wait_for_size(&mut harness, "the size of the smaller window", small);
    assert!(is_away(&mut harness));
    let (right, bottom) = end_of_the_grid(&mut harness);
    assert!(
        right < 700. && bottom < 300.,
        "it ends at {right}, {bottom}"
    );
    harness.picture("away_smaller");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.draw();
    harness.picture("away_smaller_dark");
    harness.act(|window, _, cx| window.switch_theme(cx));

    // What is pasted takes it too.
    harness.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned()));
    });
    harness.press("ctrl-shift-v");
    wait_for_size(&mut harness, "the size of this window, pasted in", own);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_click_that_takes_a_session_is_not_told_to_its_program() {
    // The program wants to hear of every movement, and what it is sent is
    // echoed.
    let mut harness =
        Harness::start(r"printf '\033[?1003h\033[?1006hready\r\n'; while :; do read -r _; done");
    harness.wait_for_cursor(0, 1);
    let own = own_size(&mut harness);
    let session = selected(&mut harness);
    let _other = Elsewhere::on(&harness, &session, GridSize::new(50, 6));
    harness.wait_until("the other window has it", |snapshot| {
        snapshot.size.cols == 50
    });
    assert!(is_away(&mut harness));

    harness.move_pointer(3, 3, false);
    harness.press_button(3, 3);
    harness.move_pointer(5, 3, true);
    harness.release_button(5, 3);
    harness.wait_until("the click took it", |snapshot| snapshot.size == own);
    assert!(!is_away(&mut harness));
    harness.settle();
    assert_eq!(harness.screen().row_text(1), "");

    // The next one is for the program, as ever.
    harness.click(3, 3);
    harness.wait_until("the program is told of the next one", |snapshot| {
        snapshot.row_text(1).contains("^[[<0;4;4M^[[<0;4;4m")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn coming_back_to_a_tab_or_to_the_window_takes_its_session() {
    let mut harness = Harness::start(CORNERS);
    let own = own_size(&mut harness);
    wait_for_size(&mut harness, "the size of the window", own);
    let session = selected(&mut harness);
    let small = GridSize::new(50, 6);

    // Taken while its tab was not shown, and back when it is shown again.
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    let other = Elsewhere::on(&harness, &session, small);
    wait_until_told(&mut harness, &session, small);
    harness.press("ctrl-shift-tab");
    assert_eq!(selected(&mut harness), session);
    wait_for_size(&mut harness, "the tab was opened again", own);

    // The same for the whole window. The one that comes over it shows the
    // other tab.
    let two = harness
        .act_for(|window| window.sessions.iter().map(|known| known.id.clone()).max())
        .expect("there are two");
    let options = Options {
        session: Some(two.as_str().to_owned()),
        ..Options::default()
    };
    let over = open_window(&mut harness.cx, &harness.connector, &options);
    other.terminal.take();
    wait_for_size(&mut harness, "the other computer has it", small);
    assert!(is_away(&mut harness));
    harness
        .cx
        .update_window(over.into(), |_, window, _| window.remove_window())
        .expect("it is open");
    let window = harness.window;
    activate(&mut harness.cx, window);
    wait_for_size(&mut harness, "the window has the focus again", own);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_window_that_is_left_alone_takes_nothing() {
    let mut harness = Harness::start(CORNERS);
    let own = own_size(&mut harness);
    wait_for_size(&mut harness, "the size of the window", own);
    let first = selected(&mut harness);
    harness.start_session("printf two; cat");
    harness.wait_until("the second session", |snapshot| {
        snapshot.row_text(0) == "two"
    });
    let second = selected(&mut harness);
    let small = GridSize::new(50, 6);
    let other = Elsewhere::on(&harness, &first, small);
    wait_until_told(&mut harness, &first, small);

    // The tab it shows is closed from elsewhere, long after its user left:
    // what comes in its place is looked at, and left as it is.
    harness.act(|window, _, _| window.forget_acts());
    let socket = harness.connector.runtime_dir.daemon_socket();
    let closing = Client::connect(&socket, "test laptop", |_| {}).expect("connect");
    let closed = second.clone();
    let closing = std::thread::spawn(move || closing.close_session(&closed));
    harness.wait_for_window("the first session is shown", |window| {
        window.selected() == Some(&first)
    });
    closing
        .join()
        .expect("it was asked")
        .expect("it was closed");
    wait_for_size(&mut harness, "as the other window has it", small);
    assert!(is_away(&mut harness));

    // So is it when the window finds its daemon again.
    drop(other);
    harness.stop_daemon();
    harness.wait_for_window("the window knows it is disconnected", |window| {
        window.disconnected().is_some()
    });
    harness.start_daemon();
    harness.press("y");
    harness.wait_for_window("the window is connected again", |window| {
        window.disconnected().is_none() && window.sessions.len() == 1
    });
    wait_for_size(&mut harness, "nothing was taken", small);
    assert!(is_away(&mut harness));

    // And its user has it as soon as they are there.
    harness.press("a");
    wait_for_size(&mut harness, "the size of the window again", own);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_tab_that_follows_one_the_user_closed_is_taken() {
    let mut harness = Harness::start(CORNERS);
    let own = own_size(&mut harness);
    wait_for_size(&mut harness, "the size of the window", own);
    let first = selected(&mut harness);
    harness.start_session("read -r _");
    harness.wait_for_window("the second session", |window| {
        window.selected().is_some_and(|shown| *shown != first)
    });
    harness.wait_for_cursor(0, 0);
    let small = GridSize::new(50, 6);
    let other = Elsewhere::on(&harness, &first, small);
    wait_until_told(&mut harness, &first, small);

    // The program is left from here.
    let second = selected(&mut harness);
    harness.press("enter");
    harness.wait_for_window("its program ended", |window| {
        let mut known = window.sessions.iter();
        known.any(|known| known.id == second && known.exit.is_some())
    });
    harness.press("ctrl-shift-w");
    harness.wait_for_window("the first session is shown", |window| {
        window.selected() == Some(&first)
    });
    wait_for_size(&mut harness, "the size of the window again", own);
    drop(other);
}
