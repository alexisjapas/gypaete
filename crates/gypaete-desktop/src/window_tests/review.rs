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
pub(super) fn wait_for_changes(harness: &mut Harness, what: &str, done: impl Fn(&Changes) -> bool) {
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

/// Opens the changes of the place that is shown, with all the room: the keys
/// are for them then.
pub(super) fn open_whole(harness: &mut Harness) {
    harness.press("ctrl-shift-d");
    harness.draw();
    harness.press("ctrl-shift-f");
    harness.draw();
    assert!(harness.act_for(|window| window.is_side_whole()));
}

/// Whether all there is to read of what is not folded is there.
pub(super) fn all_is_read(changes: &Changes) -> bool {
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
pub(super) fn a_worktree_with_changes(harness: &mut Harness) -> (PathBuf, PathBuf, SessionId) {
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
fn the_changes_of_a_worktree_are_shown_in_the_place_of_its_terminal_when_asked() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, work, session) = a_worktree_with_changes(&mut harness);

    open_whole(&mut harness);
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

    // The keys are not for the terminal: Escape puts it back, and the changes
    // are opened again.
    harness.press("escape");
    harness.draw();
    assert_eq!(changes(&mut harness, |_| ()), None);
    harness.press("h i enter");
    harness.wait_until("the terminal has the keys", |snapshot| {
        snapshot.row_text(0) == "twohi"
    });
    open_whole(&mut harness);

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

    // Its tab brings its terminal back beside them, and another place has its
    // own.
    harness.click_on(&format!("tab:{session}"));
    harness.draw();
    assert!(changes(&mut harness, |_| ()).is_some());
    assert!(!harness.act_for(|window| window.is_side_whole()));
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
    harness.draw();
    // There is no room for the terminal too.
    assert!(harness.act_for(|window| window.is_side_whole()));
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
    open_whole(&mut harness);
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

/// The comments of the place that is shown, as the window keeps them.
fn comments(harness: &mut Harness) -> Vec<(String, String)> {
    harness.draw();
    let kept = changes(harness, |changes| changes.in_order());
    kept.expect("they are shown")
        .into_iter()
        .map(|comment| {
            (
                format!("{}, {}", comment.path, comment.where_it_is()),
                comment.words,
            )
        })
        .collect()
}

pub(super) fn type_words(harness: &mut Harness, words: &str) {
    harness
        .cx
        .update_window(harness.window.into(), |_, window, cx| {
            for character in words.chars() {
                let mut key = gpui::Keystroke::parse("a").expect("a key");
                key.key = character.to_string();
                key.key_char = Some(character.to_string());
                if character == ' ' {
                    key.key = "space".to_owned();
                }
                window.dispatch_keystroke(key, cx);
            }
        })
        .expect("window is open");
    harness.draw();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn lines_are_commented_on_and_the_comments_are_sent_to_the_agent_at_once() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, work, _) = a_worktree_with_changes(&mut harness);
    open_whole(&mut harness);
    wait_for_changes(&mut harness, "all of it is read", all_is_read);

    // A click on a line opens a box under it. What is typed is for it, and
    // no key of the page.
    harness.press("n n n n");
    harness.click_on("change-line:3:4");
    type_words(&mut harness, "n'est pas à Zéro, r c");
    harness.press("shift-enter");
    type_words(&mut harness, "twice x");
    harness.press("backspace backspace");
    harness.draw();
    harness.picture("comment_written");
    harness.press("enter");
    let first = (
        "src/list.rs, line 7".to_owned(),
        "n'est pas à Zéro, r c\ntwice".to_owned(),
    );
    assert_eq!(comments(&mut harness), std::slice::from_ref(&first));

    // Several lines, dragged over; and one left with Escape is not made.
    let from = harness.middle_of_part("change-line:3:11");
    let to = harness.middle_of_part("change-line:3:13");
    harness.press_button_at(from);
    harness.drag_to(to);
    harness.picture("lines_dragged");
    harness.release_button_at(to);
    harness.draw();
    type_words(&mut harness, "Clamp it");
    harness.press("escape");
    assert_eq!(comments(&mut harness).len(), 1);
    harness.press_button_at(from);
    harness.drag_to(to);
    harness.release_button_at(to);
    harness.draw();
    type_words(&mut harness, "Clamp it.");
    harness.click_on("keep-comment");
    let made = comments(&mut harness);
    assert_eq!(made.len(), 2);
    assert_eq!(made[1].1, "Clamp it.");
    assert!(made[1].0.starts_with("src/list.rs, lines "), "{made:?}");

    // With the keys alone, on what is not committed.
    harness.press("n n n");
    harness.draw();
    harness.press("n");
    harness.draw();
    harness.press("down shift-down c");
    harness.draw();
    type_words(&mut harness, "Both?");
    harness.press("enter");
    assert_eq!(comments(&mut harness).len(), 3);
    harness.press("p p p p p");
    harness.draw();

    // A comment is changed, or deleted, from its box.
    harness.click_on("comment:2");
    harness.press("ctrl-a");
    type_words(&mut harness, "Clamp at zero.");
    harness.press("enter");
    harness.draw();
    assert_eq!(comments(&mut harness)[1].1, "Clamp at zero.");
    harness.picture("comments");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.draw();
    harness.picture("comments_dark");
    harness.act(|window, _, cx| window.switch_theme(cx));

    // Nobody is there to take them in. The agent that comes shows what it
    // is sent as it is sent.
    let agent = work.join("../claude");
    std::fs::write(
        &agent,
        "#!/bin/sh\nstty raw -echo\necho ready\nexec cat -v\n",
    )
    .expect("write the agent");
    std::fs::set_permissions(&agent, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("it can be run");
    harness.press("ctrl-enter");
    harness.draw();
    let start = |harness: &mut Harness| {
        let known = harness
            .window
            .update(&mut harness.cx, |window, _, _| window.sessions.len())
            .expect("window is open");
        let (program, path) = (agent.to_string_lossy().into_owned(), work.clone());
        harness.act(move |window, w, cx| {
            let create = CreateSession {
                cwd: path.to_string_lossy().into_owned(),
                ..session_to_create(&[program])
            };
            window.start(create, None, w, cx);
        });
        harness.wait_for_window("the agent is there", |window| {
            window.sessions.len() == known + 1
        });
        harness.wait_until("it is ready", |snapshot| snapshot.row_text(0) == "ready");
        harness
            .window
            .update(&mut harness.cx, |window, _, _| {
                window.selected().cloned().expect("it is shown")
            })
            .expect("window is open")
    };
    let claude = start(&mut harness);
    let status = |harness: &mut Harness, session: &SessionId, kind, status| {
        harness.report(session, AgentEvent::new(kind));
        harness.wait_for_window("its status is known", |window| {
            let mut sessions = window.sessions.iter();
            sessions.any(|known| known.id == *session && known.status == status)
        });
    };
    status(
        &mut harness,
        &claude,
        AgentEventKind::TurnStarted,
        Status::Working,
    );
    // The terminal that was opened is beside them.
    harness.press("ctrl-shift-f");
    harness.draw();
    harness.picture("comments_agent_at_work");
    // It is at work: nothing is sent, by a click nor by a key.
    harness.click_on(&format!("send-comments:{claude}"));
    harness.press("ctrl-enter");
    // It is between two turns while its tests run: it can be told already.
    let in_background = |harness: &mut Harness, count| {
        harness.wait_for_window("its tasks are known", |window| {
            let mut sessions = window.sessions.iter();
            sessions.any(|known| known.id == claude && known.background_tasks == count)
        });
    };
    harness.report(
        &claude,
        AgentEvent::new(AgentEventKind::TurnEnded)
            .background_tasks(1)
            .detail("in background: Run the tests"),
    );
    in_background(&mut harness, 1);
    assert_eq!(comments(&mut harness).len(), 3);
    harness.picture("comments_to_send");
    harness.click_on(&format!("send-comments:{claude}"));
    harness.wait_for_window("they are on their way", |window| {
        window.reviews_are_on_their_way()
    });
    // Until it is seen to have started, they are kept.
    harness.draw();
    harness.picture("comments_on_their_way");
    assert_eq!(comments(&mut harness).len(), 3);
    harness.report(&claude, AgentEvent::new(AgentEventKind::TurnStarted));
    in_background(&mut harness, 0);
    assert_eq!(comments(&mut harness), []);
    harness.click_on(&format!("tab:{claude}"));
    harness.wait_until("the message was sent", |snapshot| {
        (0..snapshot.size.rows).any(|row| snapshot.row_text(row).contains("[201~^M"))
    });
    harness.picture("comments_received");

    // With two agents, the user says which one. The worktree is not merged
    // while there are comments that nobody was told.
    status(
        &mut harness,
        &claude,
        AgentEventKind::TurnEnded,
        Status::Done,
    );
    let other = start(&mut harness);
    status(&mut harness, &other, AgentEventKind::Started, Status::Idle);
    harness.press("ctrl-shift-f");
    harness.draw();
    harness.press("n");
    harness.click_on("change-line:3:4");
    type_words(&mut harness, "One more.");
    // It is not lost by going elsewhere.
    harness.click_on(&place("app", ""));
    harness.click_on("changes");
    harness.draw();
    harness.click_on(&place("app", "fix"));
    open_whole(&mut harness);
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    assert_eq!(comments(&mut harness).len(), 1);
    harness.press("ctrl-enter");
    harness.draw();
    harness.picture("comments_two_agents");
    // No agent was chosen: nothing is sent.
    assert_eq!(comments(&mut harness).len(), 1);
    harness.click_on(&format!("send-comments:{other}"));
    harness.wait_for_window("they are on their way", |window| {
        window.reviews_are_on_their_way()
    });
    status(
        &mut harness,
        &other,
        AgentEventKind::TurnStarted,
        Status::Working,
    );
    assert_eq!(comments(&mut harness), []);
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
    open_whole(&mut harness);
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

pub(super) fn print_draws(harness: &mut Harness, what: &str, before: impl Fn(&mut Harness)) {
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

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_changes_are_beside_the_terminal_which_keeps_the_keys() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1400., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (_, _, session) = a_worktree_with_changes(&mut harness);
    let columns = harness.screen().size.cols;

    harness.press("ctrl-shift-d");
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    harness.wait_until("the terminal has less room", |snapshot| {
        snapshot.size.cols < columns
    });
    harness.press("h i enter");
    harness.wait_until("the terminal has the keys", |snapshot| {
        (0..snapshot.size.rows).any(|row| snapshot.row_text(row).ends_with("hi"))
    });
    harness.picture("changes_beside");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.draw();
    harness.picture("changes_beside_dark");
    harness.act(|window, _, cx| window.switch_theme(cx));

    // A click gives the keys to what it is on.
    harness.click_on("change:notes.txt");
    harness.draw();
    assert!(harness.act_for(|window| window.keys_are_for_side()));
    let columns = harness.screen().size.cols;
    harness.click(1, 1);
    harness.draw();
    assert!(!harness.act_for(|window| window.keys_are_for_side()));

    // Their edge is dragged, and two clicks put it back.
    let before = harness.part("side");
    let edge = harness.middle_of_part("side-edge");
    harness.press_button_at(edge);
    harness.drag_to(point(edge.x + px(20.), edge.y));
    harness.drag_to(point(edge.x + px(100.), edge.y));
    harness.release_button_at(point(edge.x + px(100.), edge.y));
    harness.draw();
    let after = harness.part("side");
    assert!(before.size.width - after.size.width > px(80.));
    harness.wait_until("the terminal has more room", |snapshot| {
        snapshot.size.cols > columns
    });
    harness.click_twice_on("side-edge");
    harness.draw();
    assert_eq!(harness.part("side"), before);

    // All the room, and back, from their buttons.
    harness.click_on("spread-side");
    harness.draw();
    assert!(harness.act_for(|window| window.is_side_whole() && window.is_covered()));
    harness.click_on("side-beside");
    harness.draw();
    assert!(!harness.act_for(|window| window.is_covered()));
    // They stay when another tab is shown, and go with their button.
    harness.click_on(&format!("tab:{session}"));
    harness.draw();
    assert!(changes(&mut harness, |_| ()).is_some());
    harness.click_on("close-side");
    harness.draw();
    assert_eq!(changes(&mut harness, |_| ()), None);

    // A window that becomes too narrow for both keeps them, and the keys
    // are for what is seen.
    harness.press("ctrl-shift-d");
    harness.draw();
    harness.resize(700., 500.);
    harness.draw();
    harness.draw();
    assert!(harness.act_for(|window| window.is_side_whole()));
    harness.press("escape");
    harness.draw();
    assert_eq!(changes(&mut harness, |_| ()), None);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_branch_is_pushed_from_the_window_and_what_others_pushed_is_fetched() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1400., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, _, _) = a_worktree_with_changes(&mut harness);
    let shared = app.join("../shared.git");
    let shared_path = shared.to_string_lossy().into_owned();
    git(&app, &["init", "--quiet", "--bare", &shared_path]);
    git(&app, &["remote", "add", "origin", &shared_path]);
    git(
        &app,
        &["push", "--quiet", "--set-upstream", "origin", "main"],
    );
    write(&app, "more", "more\n");
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "more"]);
    let of_main = |window: &Workspace| window.worktrees[0].remote.clone().unwrap_or_default();

    harness.click_on(&place("app", ""));
    harness.wait_for_window("there is something to push", |window| {
        of_main(window).ahead == 1
    });
    harness.press("ctrl-shift-d");
    harness.draw();
    harness.picture("branch_to_push");
    harness.click_on("push");
    harness.wait_for_window("it was pushed", |window| {
        let there = of_main(window);
        there.exists && there.ahead == 0
    });
    assert_eq!(
        git_says(&shared, &["rev-parse", "main"]),
        git_says(&app, &["rev-parse", "main"])
    );

    // Somebody else pushes.
    let other = app.join("../other");
    let other_path = other.to_string_lossy().into_owned();
    git(
        &app,
        &[
            "clone",
            "--quiet",
            "--branch",
            "main",
            &shared_path,
            &other_path,
        ],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.com"]);
    write(&other, "theirs", "theirs\n");
    git(&other, &["add", "."]);
    git(&other, &["commit", "--quiet", "--message", "theirs"]);
    git(&other, &["push", "--quiet", "origin", "HEAD:main"]);
    harness.wait_for_window("nothing goes on", |window| !window.is_exchanging());
    harness.draw();
    harness.click_on("fetch");
    harness.wait_for_window("it is known", |window| of_main(window).behind == 1);
    harness.wait_for_window("nothing goes on", |window| !window.is_exchanging());
    harness.draw();
    harness.picture("branch_to_pull");
    harness.click_on("pull");
    harness.wait_for_window("it was pulled", |window| of_main(window).behind == 0);
    assert!(app.join("theirs").exists());

    // What goes wrong is said.
    std::fs::remove_dir_all(&shared).expect("remove it");
    harness.wait_for_window("nothing goes on", |window| !window.is_exchanging());
    harness.draw();
    harness.click_on("fetch");
    harness.wait_for_window("it is said", |window| {
        matches!(window.said, Some(Said::Refusal { .. }))
    });
    harness.picture("branch_not_fetched");
}

/// Whether the summary of what is compared is told in its short form.
fn summary(harness: &mut Harness) -> bool {
    harness.draw();
    let view = harness
        .act_for(|window| window.review().cloned())
        .expect("the changes are shown");
    harness
        .cx
        .update_window(harness.window.into(), |_, _, cx| {
            view.read(cx).summary_is_shortened()
        })
        .expect("window is open")
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_summary_of_the_changes_is_told_short_when_it_has_not_the_room_for_all_of_it() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 700.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    a_worktree_with_changes(&mut harness);
    harness.press("ctrl-shift-d");
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    harness.draw();
    harness.draw();

    // Beside the terminal there is only room for the count of the files.
    let shortened = summary(&mut harness);
    assert!(
        shortened,
        "the whole sentence does not fit beside the terminal"
    );
    harness.picture("summary_short");

    // With all the room, the whole sentence is there.
    harness.click_on("spread-side");
    harness.draw();
    harness.draw();
    let shortened = summary(&mut harness);
    assert!(!shortened, "the whole sentence fits with all the room");
    harness.picture("summary_whole");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_line_that_is_cut_has_its_dots_whole_in_small_capitals() {
    use crate::voices::{Fitting, Voices};

    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness
        .window
        .update(&mut harness.cx, |_, window, _| {
            let said = Voices::ours("7 files changed since it left ").and(Voices::theirs("main"));
            let style = window.text_style();
            let fitting = Fitting::new(&said, None, "…".into(), &style, window);
            let whole = fitting.choose(None, window).0.width();
            let mut cut = 0;
            // Every room that is less than the whole.
            let mut room = px(10.);
            while room < whole {
                let (line, _) = fitting.choose(Some(room), window);
                assert!(
                    line.width() <= room,
                    "{:?} is wider than {room:?}: {:?}",
                    line.text,
                    line.width()
                );
                assert!(
                    line.text.ends_with('…'),
                    "{:?} does not say that it is cut",
                    line.text
                );
                assert!(
                    !line.text.trim_end_matches('…').ends_with(' '),
                    "{:?} has a space before its dots",
                    line.text
                );
                cut += 1;
                room += px(3.);
            }
            assert!(cut > 10);
            // What fits is not cut.
            let (line, shortened) = fitting.choose(Some(whole), window);
            assert_eq!(line.text.as_ref(), &*said);
            assert!(!shortened);
        })
        .expect("window is open");
}

/// What git says of a working tree.
fn git_says(directory: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_not_committed_is_committed_from_under_its_heading() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, path, _) = a_worktree_with_a_tab(&mut harness);
    let work = PathBuf::from(path);
    git(&app, &["config", "user.name", "Test"]);
    git(&app, &["config", "user.email", "test@example.invalid"]);
    write(&work, "README", "two\n");
    write(&work, "src/left.rs", "pub const LEFT: bool = true;\n");
    open_whole(&mut harness);
    let uncommitted = |changes: &Changes| {
        changes
            .files
            .iter()
            .filter(|file| file.file.uncommitted)
            .count()
    };
    wait_for_changes(&mut harness, "what is not committed is read", |changes| {
        all_is_read(changes) && uncommitted(changes) == 2
    });

    // Nothing is committed without words.
    harness.click_on("commit-changes");
    harness.click_on("commit-message");
    harness.press("enter");
    harness.draw();
    assert_eq!(git_says(&work, &["rev-list", "--count", "HEAD"]), "1");

    // The keys of the page are not taken by the box.
    type_words(&mut harness, "chore: what was left n");
    harness.press("shift-enter");
    type_words(&mut harness, "Two files.");
    harness.draw();
    harness.picture("commit_written");
    harness.press("enter");
    wait_for_changes(&mut harness, "all of it is committed", |changes| {
        uncommitted(changes) == 0
    });
    assert_eq!(
        git_says(&work, &["log", "-1", "--format=%B"]),
        "chore: what was left n\nTwo files."
    );
    assert_eq!(git_says(&work, &["status", "--porcelain"]), "");
    harness.picture("commit_done");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_changes_follow_the_zoom() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1200., 760.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    a_worktree_with_changes(&mut harness);
    open_whole(&mut harness);
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    harness.press("n n n n");
    harness.draw();
    let line = harness.part("change-line:3:4");
    let tab = harness.part("new-tab");
    // 110, 125, 150, 175, 200.
    harness.press("ctrl-+ ctrl-+ ctrl-+ ctrl-+ ctrl-+");
    harness.draw();
    harness.picture("changes_zoomed");
    let zoomed = harness.part("change-line:3:4");
    assert_eq!(zoomed.size.height, line.size.height * 2.);
    assert!(zoomed.origin.y > line.origin.y, "the lines above grew too");
    let larger = harness.part("new-tab").size;
    assert_eq!(larger.width, tab.size.width * 2., "so does the rest");
    harness.press("ctrl-0");
    harness.draw();
    assert_eq!(harness.part("change-line:3:4"), line);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_commits_follow_the_branch_and_the_tabs_are_counted_apart() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 520.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let (app, _, _) = a_worktree_with_a_tab(&mut harness);
    let shared = app.join("../shared.git");
    let shared_path = shared.to_string_lossy().into_owned();
    git(&app, &["init", "--quiet", "--bare", &shared_path]);
    git(&app, &["remote", "add", "origin", &shared_path]);
    git(
        &app,
        &["push", "--quiet", "--set-upstream", "origin", "main"],
    );
    for name in ["one", "two", "three"] {
        write(&app, name, "more\n");
        git(&app, &["add", "."]);
        git(&app, &["commit", "--quiet", "--message", name]);
    }
    let main = Place::new("app", "");
    harness.click_on(&place("app", ""));
    // One after the other: a tab that is left before its session was asked for
    // does not get one.
    for number in 1..=2 {
        harness.act(|window, w, cx| window.open_tab(&main, &Runs::Terminal, w, cx));
        harness.wait_for_window("the tab is there", |window| {
            places::tabs(&window.sessions, &main).count() == number
        });
    }
    harness.wait_for_window("three commits and two tabs", |window| {
        let ahead = window.worktrees[0].remote.as_ref().map(|there| there.ahead);
        let tabs = places::tabs(&window.sessions, &main).count();
        ahead == Some(3) && tabs == 2
    });
    let counted = harness.act_for(|window| {
        let tabs: Vec<&gypaete_client::SessionInfo> =
            places::tabs(&window.sessions, &main).collect();
        window.tabs_of_line(&main, &tabs)
    });
    assert_eq!(counted, Some((2, "2 tabs".to_owned())));

    // Shown and not, wide and narrow.
    let fix = place("app", "fix");
    let shown = place("app", "");
    for (width, click, name) in [
        (1100., &fix, "wide_other"),
        (1100., &shown, "wide_shown"),
        (640., &fix, "narrow_other"),
    ] {
        harness.resize(width, 520.);
        harness.click_on(click);
        for theme in ["light", "dark"] {
            harness.draw();
            harness.picture(&format!("distance_and_tabs_{name}_{theme}"));
            harness.act(|window, _, cx| window.switch_theme(cx));
        }
    }
}
