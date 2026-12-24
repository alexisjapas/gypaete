//! The changes of a worktree, in the window.

use std::path::{Path, PathBuf};

use super::*;
use crate::changes::{Changes, Row as Change};

/// What is known of the changes that are shown. `None` when they are not.
fn changes<R>(harness: &mut Harness, look: impl FnOnce(&Changes) -> R) -> Option<R> {
    harness
        .window
        .update(&mut harness.cx, |window, _, cx| {
            window.review().map(|view| look(&view.read(cx).changes))
        })
        .expect("window is open")
}

/// Draws frames until the changes that are shown satisfy `done`.
fn wait_for_changes(harness: &mut Harness, what: &str, done: impl Fn(&Changes) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        if changes(harness, &done) == Some(true) {
            return;
        }
        if Instant::now() >= deadline {
            harness.picture("never_reached");
            panic!("never reached: {what}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether all there is to read of what is not folded is there.
fn all_is_read(changes: &Changes) -> bool {
    !changes.rows().is_empty()
        && !changes
            .rows()
            .iter()
            .any(|row| matches!(row, Change::Unread(_)))
}

fn write(directory: &Path, name: &str, content: impl AsRef<[u8]>) {
    let path = directory.join(name);
    std::fs::create_dir_all(path.parent().expect("a directory")).expect("create it");
    std::fs::write(path, content).expect("write a file");
}

const LIBRARY: &str = "\
//! Scrolls a list.

/// Where the list is.
pub struct List {
    offset: i32,
    rows: Vec<String>,
}

impl List {
    /// Moves the list by `lines`.
    pub fn scroll(&mut self, lines: i32) {
        self.offset += lines;
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}
";

/// A worktree `fix` with one tab, whose branch changed files in every way,
/// and that holds what is not committed.
fn a_worktree_with_changes(harness: &mut Harness) -> (PathBuf, PathBuf, SessionId) {
    let (app, path, session) = a_worktree_with_a_tab(harness);
    let work = PathBuf::from(path);
    write(&app, "src/list.rs", LIBRARY);
    write(
        &app,
        "src/old_name.rs",
        "// one\n// two\n// three\n// four\n",
    );
    write(&app, "notes.txt", "to do\nand more\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "files"]);
    git(&work, &["merge", "--quiet", "main"]);
    let scrolled = LIBRARY
        .replace(
            "        self.offset += lines;\n",
            "        // The wheel turns the other way.\n        self.offset -= lines;\n        \
             self.offset = self.offset.clamp(0, self.rows.len() as i32);\n",
        )
        .replace(
            "    rows: Vec<String>,\n",
            "    rows: Vec<String>,\n\tdone: bool,\n",
        );
    write(&work, "src/list.rs", &scrolled);
    write(&work, "src/wheel.rs", "pub const LINES: i32 = 3;\n");
    write(&work, "docs/a picture.png", b"\x89PNG\0\0\0");
    git(&work, &["mv", "src/old_name.rs", "src/new_name.rs"]);
    git(&work, &["rm", "--quiet", "notes.txt"]);
    let lock: String = (0..1200).map(|number| format!("line {number}\n")).collect();
    write(&work, "list.lock", lock);
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "--message", "work"]);
    // What the main working tree has since is not what changed here.
    write(&app, "elsewhere", "elsewhere\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "elsewhere"]);
    write(
        &work,
        "src/list.rs",
        scrolled.replace("//! Scrolls a list.", "//! Scrolls a list, both ways."),
    );
    write(&work, "scratch", "not told to git\n");
    (app, work, session)
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_changes_of_a_worktree_are_shown_in_the_place_of_its_terminal() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, work, session) = a_worktree_with_changes(&mut harness);

    harness.press("ctrl-shift-d");
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    let told = changes(&mut harness, |changes| {
        let files = changes.files.iter();
        let told = files.map(|file| (file.file.path.clone(), file.file.uncommitted, file.folded));
        told.collect::<Vec<_>>()
    });
    let told = told.expect("they are shown");
    let told: Vec<_> = told
        .iter()
        .map(|(path, uncommitted, folded)| (path.as_str(), *uncommitted, *folded))
        .collect();
    assert_eq!(
        told,
        [
            ("docs/a picture.png", false, false),
            ("list.lock", false, true),
            ("notes.txt", false, false),
            ("src/list.rs", false, false),
            ("src/new_name.rs", false, false),
            ("src/wheel.rs", false, false),
            ("scratch", true, false),
            ("src/list.rs", true, false),
        ]
    );
    harness.picture("changes");
    harness.press("n n n n n");
    harness.draw();
    harness.press("down down down down down down");
    harness.draw();
    harness.picture("changes_of_a_file");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.draw();
    harness.picture("changes_of_a_file_dark");
    harness.press("home");
    harness.draw();
    harness.picture("changes_dark");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.press("end");
    harness.draw();
    harness.draw();
    harness.picture("changes_at_the_end");

    // A file is folded, and unfolded: what was long is read then.
    let rows = |harness: &mut Harness| {
        changes(harness, |changes| changes.rows().len()).expect("they are shown")
    };
    harness.press("home");
    let before = rows(&mut harness);
    harness.click_on("change:notes.txt");
    assert!(rows(&mut harness) < before);
    harness.press("enter");
    assert_eq!(rows(&mut harness), before);
    harness.click_on("change:list.lock");
    wait_for_changes(&mut harness, "the long file is read", |changes| {
        all_is_read(changes) && changes.files[1].lines.len() == 1200
    });
    harness.press("left");
    assert_eq!(rows(&mut harness), before);

    // The keys are not for the terminal: Escape puts it back, and the tab
    // of the changes leads to them again.
    harness.press("escape");
    harness.draw();
    assert_eq!(changes(&mut harness, |_| ()), None);
    harness.press("h i enter");
    harness.wait_until("the terminal has the keys", |snapshot| {
        snapshot.row_text(0) == "twohi"
    });
    harness.click_on("changes");
    assert!(changes(&mut harness, |_| ()).is_some());

    // An agent ends its turn: what changed since is there.
    write(&work, "one more", "one more\n");
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.report(&session, AgentEvent::new(AgentEventKind::TurnEnded));
    wait_for_changes(&mut harness, "the changes follow", |changes| {
        changes.files.len() == 9 && all_is_read(changes)
    });
    // By hand too.
    std::fs::remove_file(work.join("one more")).expect("remove it");
    harness.click_on("refresh-changes");
    wait_for_changes(&mut harness, "it was compared again", |changes| {
        changes.files.len() == 8
    });

    // Its tab puts its terminal back, and another place has its own.
    harness.click_on(&format!("tab:{session}"));
    assert_eq!(changes(&mut harness, |_| ()), None);
    harness.click_on("changes");
    harness.click_on(&place("app", ""));
    assert_eq!(changes(&mut harness, |_| ()), None);
    harness.click_on("changes");
    harness.wait_for_window("the main working tree is reviewed", |window| {
        window.place == Place::new("app", "")
    });
    wait_for_changes(&mut harness, "nothing changed there", |changes| {
        !changes.told.head.is_empty() && changes.files.is_empty()
    });
    harness.picture("changes_nothing");
    harness.resize(640., 420.);
    harness.click_on(&place("app", "fix"));
    harness.click_on("changes");
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    harness.picture("changes_small");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_large_change_is_read_as_it_is_looked_at() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, path, _) = a_worktree_with_a_tab(&mut harness);
    let work = PathBuf::from(path);
    for number in 0..400 {
        let content: String = (0..100).map(|line| format!("{number}: {line}\n")).collect();
        write(&work, &format!("many/{number:03}"), content);
    }
    let long: String = (0..30_000).map(|line| format!("line {line}\n")).collect();
    write(&work, "zlong", long);
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "--message", "a lot"]);
    harness.press("ctrl-shift-d");
    let read = |changes: &Changes| {
        let files = changes.files.iter();
        files.filter(|file| !file.lines.is_empty()).count()
    };
    wait_for_changes(&mut harness, "the first files are read", |changes| {
        read(changes) > 1
    });
    // Nothing goes on once what is on the screen is there.
    let deadline = Instant::now() + TIMEOUT;
    let mut before = 0;
    loop {
        for _ in 0..10 {
            harness.draw();
            std::thread::sleep(Duration::from_millis(10));
        }
        let now = changes(&mut harness, read).expect("they are shown");
        if now == before {
            break;
        }
        assert!(Instant::now() < deadline, "it never ends");
        before = now;
    }
    assert!(before < 5, "{before} files were read");

    // The last one is long: it is read part by part, up to its end.
    harness.press("end");
    wait_for_changes(&mut harness, "the last files are read", |changes| {
        !changes.files[399].lines.is_empty()
    });
    harness.click_on("change:zlong");
    harness.press("end");
    wait_for_changes(&mut harness, "its end is there", |changes| {
        changes.files[400].lines.len() == 30_000 && changes.to_ask(400).is_none()
    });
    harness.press("end");
    harness.draw();
    harness.picture("changes_long");
}

/// Prints what a large change costs, for `docs/performance.md`: run it alone,
/// in a release build, with `--nocapture`.
#[test]
#[ignore = "requires a graphics adapter and fonts"]
fn what_a_large_change_costs_is_printed() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1240., 660.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, path, _) = a_worktree_with_a_tab(&mut harness);
    let work = PathBuf::from(path);
    for number in 0..1000 {
        let content: String = (0..200)
            .map(|line| format!("    let line_{line} = \"of the file {number}\";\n"))
            .collect();
        write(&work, &format!("many/{number:03}.rs"), content);
    }
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "--message", "a lot"]);
    print_draws(&mut harness, "the terminal", |_| {});
    let asked = Instant::now();
    harness.press("ctrl-shift-d");
    wait_for_changes(&mut harness, "the list is there", |changes| {
        !changes.files.is_empty()
    });
    println!("the list of 1000 files: {:?}", asked.elapsed());
    wait_for_changes(&mut harness, "what is on the screen is read", |changes| {
        !changes.files[0].lines.is_empty()
    });
    println!("the lines of the first file: {:?}", asked.elapsed());
    print_draws(&mut harness, "the changes", |_| {});
    print_draws(
        &mut harness,
        "the changes, a page further each time",
        |harness| {
            harness.press("pagedown");
        },
    );
}

fn print_draws(harness: &mut Harness, what: &str, before: impl Fn(&mut Harness)) {
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            before(harness);
            harness.cx.run_until_parked();
            let started = Instant::now();
            harness.draw_meanwhile();
            started.elapsed()
        })
        .collect();
    times.sort();
    println!("{what}: p50 {:?}, p99 {:?}", times[100], times[198]);
}
