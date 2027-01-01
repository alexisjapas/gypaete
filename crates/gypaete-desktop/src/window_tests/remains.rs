//! The worktrees that somebody who works without Gypaete left behind: those
//! that are finished go together, and what was left unfinished is taken up.

use std::path::{Path, PathBuf};

use super::gallery::{ALL, WIDE, WIDE_AND_NARROW, show};
use super::*;
use crate::status::Mark;
use crate::workspace::Said;

const HOUR: u64 = 3600;

/// The finished ones, with how many hours ago each was left.
const FINISHED: [(&str, u64); 4] = [
    ("link-port", 30),
    ("quiet-tray", 30),
    ("repo-order", 75),
    ("zoom-steps", 5),
];

/// A worktree made with git itself, next to the repository.
fn add_by_hand(app: &Path, name: &str) -> PathBuf {
    let path = app.with_file_name(format!("outside-{name}"));
    let at = path.to_str().expect("a path that is text");
    git(app, &["worktree", "add", "--quiet", "-b", name, at]);
    path
}

fn commit_by_hand(worktree: &Path, file: &str) {
    std::fs::write(worktree.join(file), "work\n").expect("write a file");
    git(worktree, &["add", file]);
    git(worktree, &["commit", "--quiet", "--message", file]);
}

/// Has a worktree look as if nothing moved there for so many hours.
fn leave_for(worktree: &Path, hours: u64, changed: &[&str]) {
    let pointer = std::fs::read_to_string(worktree.join(".git")).expect("an attached worktree");
    let own = pointer.trim().trim_start_matches("gitdir: ");
    let of_git = ["logs/HEAD", "index"].map(|name| Path::new(own).join(name));
    let files = changed.iter().map(|file| worktree.join(file));
    let then = std::time::SystemTime::now() - Duration::from_secs(hours * HOUR);
    for file in of_git.into_iter().chain(files) {
        std::fs::File::open(&file)
            .and_then(|file| file.set_modified(then))
            .expect("the date is set");
    }
}

/// A repository `app` with four worktrees whose work was merged with git, one
/// that was left unfinished, and one where nothing was done yet.
fn left_behind() -> (Harness, PathBuf) {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let app = add_a_repository(&mut harness, "app");
    for (name, hours) in FINISHED {
        let worktree = add_by_hand(&app, name);
        commit_by_hand(&worktree, name);
        git(&app, &["merge", "--quiet", "--no-edit", name]);
        leave_for(&worktree, hours, &[]);
    }
    let unfinished = add_by_hand(&app, "fold-lines");
    commit_by_hand(&unfinished, "first-part");
    commit_by_hand(&unfinished, "second-part");
    std::fs::write(unfinished.join("notes"), "more\n").expect("write a file");
    leave_for(&unfinished, 30, &["notes"]);
    leave_for(&add_by_hand(&app, "just-begun"), 30, &[]);
    list_again(&mut harness);
    harness.click_on(&place("app", ""));
    harness.wait_for_window("what is left is told", |window| {
        window.finished_in("app").len() == FINISHED.len()
    });
    (harness, app)
}

fn list_again(harness: &mut Harness) {
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
}

fn is_drawn(harness: &mut Harness, part: &str) -> bool {
    harness.draw();
    harness.act_for(|window| window.drawn.at(part).is_some())
}

fn says(harness: &mut Harness, name: &str) -> (Option<Mark>, Option<String>) {
    let place = Place::new("app", name);
    harness.act_for(|window| window.told_of(&place))
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_finished_is_one_line_and_goes_with_one_question() {
    let (mut harness, app) = left_behind();
    // One line stands for the four, and the others are as they were.
    assert!(!is_drawn(&mut harness, &place("app", "outside-link-port")));
    assert!(is_drawn(&mut harness, &place("app", "outside-fold-lines")));
    assert_eq!(says(&mut harness, "outside-just-begun"), (None, None));
    let unfinished = Some("2 commits, 1 file left".to_owned());
    assert_eq!(says(&mut harness, "outside-fold-lines"), (None, unfinished));
    show(&mut harness, "remains-folded", ALL);

    // A click shows them one by one, each with its bin.
    harness.click_on("finished:app");
    let merged = (Some(Mark::Done), Some("merged".to_owned()));
    assert_eq!(says(&mut harness, "outside-link-port"), merged);
    let bin = format!("end:{}", place("app", "outside-link-port"));
    assert!(is_drawn(&mut harness, &bin));
    show(&mut harness, "remains-unfolded", WIDE);
    harness.click_on("finished:app");

    // Refused, nothing is done.
    harness.click_on("clear:app");
    show(&mut harness, "remains-question", ALL);
    harness.press("escape");
    assert!(harness.act_for(|window| window.said.is_none()));

    // One is kept with a click, and another with the keys.
    harness.click_on("clear:app");
    harness.click_on("leaving:outside-link-port");
    harness.press("down down space");
    let wanted = harness.act_for(|window| {
        let Some(Said::Clearing(clearing)) = &window.said else {
            panic!("it is asked");
        };
        let wanted = clearing.rows.iter().filter(|row| row.wanted);
        wanted
            .map(|row| row.place.worktree.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(wanted, ["outside-repo-order", "outside-zoom-steps"]);
    show(&mut harness, "remains-question-two", WIDE);
    harness.press("enter");
    harness.wait_for_window("the two are gone", |window| {
        window.finished_in("app").len() == 2
    });
    for (name, _) in FINISHED {
        let is_kept = ["link-port", "quiet-tray"].contains(&name);
        let folder = app.with_file_name(format!("outside-{name}"));
        assert_eq!(folder.exists(), is_kept, "{name}");
        let branch = app.join(".git/refs/heads").join(name);
        assert_eq!(branch.exists(), is_kept, "{name}");
    }
    assert!(app.with_file_name("outside-fold-lines").exists());
    assert!(app.with_file_name("outside-just-begun").exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_finished_worktree_where_somebody_works_is_not_proposed_and_is_not_removed() {
    let (mut harness, app) = left_behind();
    let folder = app.with_file_name("outside-link-port");
    // Not a child of this process, which is the daemon too.
    let script = "cd \"$0\" && { sleep 600 >/dev/null 2>&1 & echo $!; }";
    let run = || {
        let started = std::process::Command::new("sh")
            .args(["-c", script])
            .arg(&folder)
            .output()
            .expect("a program is started");
        String::from_utf8_lossy(&started.stdout).trim().to_owned()
    };
    let end = |pid: &str| {
        let killed = std::process::Command::new("kill").arg(pid).status();
        assert!(killed.expect("kill runs").success());
    };

    // It came while the question was there: the daemon looks again.
    harness.click_on("clear:app");
    harness.draw();
    let pid = run();
    harness.press("enter");
    harness.wait_for_window("it is said", |window| {
        matches!(&window.said, Some(Said::Refusal { what, why })
            if what == "app › link-port was not fully removed" && why.contains("sleep runs there"))
    });
    assert!(folder.exists());
    assert!(!app.with_file_name("outside-quiet-tray").exists());
    harness.press("escape");

    // It is the only one left, on its own line, without a button.
    harness.wait_for_window("its line says it", |window| {
        let (_, words) = window.told_of(&Place::new("app", "outside-link-port"));
        words.as_deref() == Some("merged · sleep runs there")
    });
    let bin = format!("end:{}", place("app", "outside-link-port"));
    assert!(!is_drawn(&mut harness, &bin));
    show(&mut harness, "remains-busy", WIDE);

    // Once it ended, it can go, and the question says what was not seen.
    end(&pid);
    let deadline = Instant::now() + TIMEOUT;
    while !is_drawn(&mut harness, &bin) {
        assert!(Instant::now() < deadline, "it is never proposed");
        list_again(&mut harness);
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.click_on(&bin);
    show(&mut harness, "remains-one", WIDE);
    harness.press("enter");
    harness.wait_for_window("it is gone", |window| {
        let mut known = window.worktrees.iter();
        !known.any(|known| known.name == "outside-link-port")
    });
    assert!(!folder.exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn work_that_was_left_is_taken_up_by_an_agent_that_is_told_of_it() {
    let (mut harness, app) = left_behind();
    let button = format!("take-up:{}", place("app", "outside-fold-lines"));
    harness.click_on(&button);
    let told = harness.window.update(&mut harness.cx, |window, _, cx| {
        window.told_to_take_up(cx).expect("it is asked")
    });
    let told = told.expect("window is open");
    assert!(
        told.contains("the 2 commits that main does not have and what is not committed (1 file)"),
        "{told}"
    );
    show(&mut harness, "remains-take-up", WIDE_AND_NARROW);

    // Nothing starts before the user agrees.
    let before = harness.act_for(|window| window.sessions.len());
    harness.press("escape");
    assert_eq!(harness.act_for(|window| window.sessions.len()), before);

    // Somebody came back, and nothing told the window: it is looked at again
    // when the user agrees, and what they wrote stays.
    harness.click_on(&button);
    harness.press("ctrl-end space o k");
    harness.wait_for_window("it was looked at", |window| !window.is_listing());
    let back = app.with_file_name("outside-fold-lines").join("back");
    std::fs::write(&back, "at work\n").expect("write a file");
    harness.press("enter");
    let there = Place::new("app", "outside-fold-lines");
    harness.wait_for_window("somebody is seen", |window| !window.can_take_up(&there));
    harness.draw();
    assert_eq!(harness.act_for(|window| window.sessions.len()), before);
    show(&mut harness, "remains-take-up-busy", WIDE);
    harness.press("enter");
    harness.draw();
    assert_eq!(harness.act_for(|window| window.sessions.len()), before);
    harness.press("escape");
    std::fs::remove_file(&back).expect("delete it");
    list_again(&mut harness);
    harness.wait_for_window("nobody is there", |window| window.can_take_up(&there));

    // What they write is what the agent is told.
    harness.click_on(&button);
    harness.press("ctrl-end space o k enter");
    harness.wait_for_window("the agent is started there", |window| {
        let tabs = window.sessions.iter();
        let mut tabs = tabs.filter(|tab| there.holds(tab));
        tabs.any(|tab| {
            tab.args.iter().any(|arg| arg == "--")
                && tab.args.last().is_some_and(|last| last.ends_with(" ok"))
        })
    });
    assert!(!is_drawn(&mut harness, &button));
}

/// Another computer has the repository too: the finished ones stay under the
/// main working tree they are of.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_finished_stays_with_the_main_working_tree_of_its_computer() {
    let (mut harness, _) = left_behind();
    harness.act(|window, _, cx| {
        let there = gypaete_client::WorktreeInfo {
            repository: "desktop/app".to_owned(),
            branch: "main".to_owned(),
            ..gypaete_client::WorktreeInfo::default()
        };
        window.worktrees.push(there);
        let same = ("desktop/app".to_owned(), "app".to_owned());
        window.others.same.extend([same]);
        cx.notify();
    });
    harness.draw();
    let finished = harness.part("finished:app");
    let there = harness.part(&place("desktop/app", ""));
    assert!(finished.bottom() <= there.top(), "{finished:?} {there:?}");
    harness.picture("remains-two-computers");
}
