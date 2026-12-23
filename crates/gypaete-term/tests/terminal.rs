//! End-to-end tests of [`Terminal`]: a real program in a real pseudo-terminal,
//! with assertions on the grid a client would draw. No window is involved.

#![cfg(unix)]

use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use gypaete_term::pty::{Command, PtyError};
use gypaete_term::{GridSize, Snapshot, Terminal, TerminalConfig, TerminalError, TerminalEvent};

/// Generous: only reached when a test fails, and CI machines can be slow.
const TIMEOUT: Duration = Duration::from_secs(20);

fn spawn(script: &str) -> (Terminal, Receiver<TerminalEvent>) {
    let (sender, receiver) = mpsc::channel();
    let config = TerminalConfig {
        command: Command::new("sh").args(["-c", script]),
        size: GridSize::new(80, 24),
        ..TerminalConfig::default()
    };
    let terminal = Terminal::spawn(config, move |event| {
        let _ = sender.send(event);
    })
    .expect("the terminal starts");
    (terminal, receiver)
}

fn screen(terminal: &Terminal) -> String {
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    snapshot.text()
}

/// Waits for the program to exit and returns its exit code.
fn wait_for_exit(events: &Receiver<TerminalEvent>) -> Option<u32> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(remaining) {
            Ok(TerminalEvent::Exited { code }) => return code,
            Ok(_) => {}
            Err(error) => panic!("the program did not exit in time: {error}"),
        }
    }
}

/// Waits until the screen satisfies `predicate`, woken by terminal events.
fn wait_for_screen(
    terminal: &Terminal,
    events: &Receiver<TerminalEvent>,
    predicate: impl Fn(&str) -> bool,
) -> String {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let text = screen(terminal);
        if predicate(&text) {
            return text;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if events.recv_timeout(remaining).is_err() {
            panic!("the screen never matched; last content:\n{text}");
        }
    }
}

#[test]
fn shows_output_and_reports_the_exit_code() {
    let (terminal, events) = spawn("printf 'hello\\nworld\\n'; exit 3");

    assert_eq!(wait_for_exit(&events), Some(3));
    assert_eq!(screen(&terminal), "hello\nworld");
}

#[test]
fn starts_in_the_given_directory_or_ours() {
    // The program compares its directory with its argument and answers with
    // its exit code: a printed path could wrap on the grid.
    let exit_code_in = |cwd: Option<&Path>, expected: &Path| {
        let expected = expected.to_string_lossy();
        let (sender, events) = mpsc::channel();
        let config = TerminalConfig {
            command: Command {
                cwd: cwd.map(Path::to_path_buf),
                ..Command::new("sh").args([
                    "-c",
                    r#"[ "$(pwd -P)" = "$1" ]"#,
                    "sh",
                    expected.as_ref(),
                ])
            },
            ..TerminalConfig::default()
        };
        let terminal = Terminal::spawn(config, move |event| {
            let _ = sender.send(event);
        })
        .expect("the terminal starts");
        let code = wait_for_exit(&events);
        drop(terminal);
        code
    };

    let ours = std::env::current_dir()
        .and_then(|directory| directory.canonicalize())
        .expect("current directory is readable");
    let root = Path::new("/");

    assert_eq!(exit_code_in(None, &ours), Some(0));
    assert_eq!(exit_code_in(Some(root), root), Some(0));
    // The comparison can fail: the two results above mean something.
    assert_eq!(exit_code_in(Some(root), &ours), Some(1));
}

#[test]
fn a_missing_program_is_reported_as_not_found() {
    let config = TerminalConfig {
        command: Command::new("gypaete-test-no-such-program"),
        ..TerminalConfig::default()
    };
    let error = Terminal::spawn(config, |_| {}).expect_err("nothing to start");
    assert!(
        matches!(&error, TerminalError::Pty(PtyError::NotFound { .. })),
        "unexpected error: {error:?}"
    );
    assert_eq!(
        error.to_string(),
        r#"program not found: "gypaete-test-no-such-program""#
    );
}

#[test]
fn input_reaches_the_program() {
    let (terminal, events) = spawn("read -r line; echo \"got:$line\"");

    terminal.send_input(b"ping\r".to_vec());

    let text = wait_for_screen(&terminal, &events, |text| text.contains("got:ping"));
    // The first line is the terminal driver echoing what was typed.
    assert_eq!(text, "ping\ngot:ping");
    assert_eq!(wait_for_exit(&events), Some(0));
}

#[test]
fn resize_reaches_the_program() {
    let (terminal, events) = spawn("read -r _; stty size");

    terminal.resize(GridSize::new(100, 30), (8, 16));
    assert_eq!(terminal.size(), GridSize::new(100, 30));
    terminal.send_input(b"\r".to_vec());

    wait_for_screen(&terminal, &events, |text| text.contains("30 100"));
}

#[test]
fn the_program_gets_answers_to_its_queries() {
    // Ask for the cursor position (it is at row 1, column 3 after "ab"), read
    // the answer up to its final `R`, and print it back in a readable form.
    let script = r#"
        stty raw -echo
        printf 'ab\033[6n'
        answer=$(dd bs=1 count=6 2>/dev/null | tr -d '\033')
        stty sane
        printf '\r\nanswer:%s\r\n' "$answer"
    "#;
    let (terminal, events) = spawn(script);

    let text = wait_for_screen(&terminal, &events, |text| text.contains("answer:"));
    assert!(text.contains("answer:[1;3R"), "unexpected screen:\n{text}");
}

#[test]
fn dropping_the_terminal_hangs_up_on_the_program() {
    let (terminal, events) = spawn("sleep 600");

    drop(terminal);

    // The reader thread outlives the terminal just long enough to report it.
    wait_for_exit(&events);
}

#[test]
fn a_terminal_goes_on_from_the_contents_it_is_given() {
    let (sender, events) = mpsc::channel();
    let config = TerminalConfig {
        command: Command::new("sh").args(["-c", "printf 'after\\n'"]),
        size: GridSize::new(80, 24),
        // With what would make a terminal answer, and ring: nothing of it
        // reaches the program or whoever listens.
        contents: b"\x1b[32mbefore\x1b[0m\r\n\x1b[6n\x07".to_vec(),
        ..TerminalConfig::default()
    };
    let terminal = Terminal::spawn(config, move |event| {
        let _ = sender.send(event);
    })
    .expect("the terminal starts");

    let mut heard = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(remaining) {
            Ok(TerminalEvent::Exited { .. }) => break,
            Ok(event) => heard.push(event),
            Err(error) => panic!("the program did not exit in time: {error}"),
        }
    }
    assert_eq!(screen(&terminal), "before\nafter");
    assert!(!heard.contains(&TerminalEvent::Bell), "{heard:?}");
}
