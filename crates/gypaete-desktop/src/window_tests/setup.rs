//! What is set up in a project, on its page.

use super::gallery::{WIDE_AND_NARROW, client, show};
use super::project::open_the_page;
use super::*;
use gypaete_client::SetupState;

/// Writes the files of a made-up project, and commits them.
fn write(directory: &std::path::Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = directory.join(name);
        std::fs::create_dir_all(path.parent().expect("it has one")).expect("a directory");
        std::fs::write(path, text).expect("written");
    }
    git(directory, &["add", "--all"]);
    git(directory, &["commit", "--quiet", "--message", "Files"]);
}

const FILES: &[(&str, &str)] = &[
    ("README.md", "# Harbour\n\nTides and ferries on one page.\n"),
    ("CLAUDE.md", "Run `npm test` before you say it is done.\n"),
    ("package.json", "{ \"version\": \"0.4.0\" }\n"),
    ("package-lock.json", "{}\n"),
    (".gypaete/check", "#!/bin/sh\nnpm test\n"),
];

/// Draws the page as in a window that is high enough for all of it.
fn show_whole(harness: &mut Harness, name: &str) {
    harness.resize(1160., 1900.);
    harness.draw();
    harness.draw();
    if std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_some() {
        harness.act(|window, _, cx| window.switch_theme(cx));
        harness.wait_for_marble();
        harness.draw();
        harness.picture(name);
        harness.act(|window, _, cx| window.switch_theme(cx));
    }
}

pub(super) fn open_the_setup(harness: &mut Harness) {
    harness.click_on("project-setup");
    harness.wait_for_window("what is set up is told", |window| {
        !window.setup_told().is_empty()
    });
}

fn wait_for_line(harness: &mut Harness, key: &'static str, state: SetupState, skipped: bool) {
    harness.wait_for_window("the line says so", move |window| {
        window
            .setup_told()
            .contains(&(key.to_owned(), state, skipped))
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_setup_of_a_project_is_a_page_of_its_own_where_a_line_can_be_put_aside() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let harbour = add_a_repository(&mut harness, "harbour");
    write(&harbour, FILES);
    git(&harbour, &["tag", "v0.4.0"]);
    git(
        &harbour,
        &["remote", "add", "origin", "git@code.example:me/harbour.git"],
    );
    // As git writes it down once something was sent there.
    git(
        &harbour,
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    open_the_page(&mut harness, "harbour");
    open_the_setup(&mut harness);
    wait_for_line(&mut harness, "check", SetupState::ToCorrect, false);
    wait_for_line(
        &mut harness,
        "shared-instructions",
        SetupState::Missing,
        false,
    );

    // A line opens, and says that it is not for this project.
    harness.click_on("setup:licence");
    harness.click_on("setup-skip");
    wait_for_line(&mut harness, "licence", SetupState::Unknown, true);
    assert_eq!(
        client(&harness)
            .read_setup("harbour")
            .map(|it| it.lines.len())
            .ok(),
        Some(18)
    );
    harness.click_on("setup-skip");
    wait_for_line(&mut harness, "licence", SetupState::Unknown, false);
    harness.click_on("setup:licence");
    harness.click_on("setup:ignored");
    show(&mut harness, "setup", WIDE_AND_NARROW);
    show_whole(&mut harness, "setup-whole");

    // What changed is seen when the user comes back to it.
    write(&harbour, &[(".gitignore", "node_modules/\n")]);
    harness.click_on("project-setup");
    wait_for_line(&mut harness, "ignored", SetupState::InPlace, false);

    // The rest of the page is there again.
    harness.click_on("project-overview");
    harness.draw();
    assert!(harness.act_for(|window| window.drawn.at("setup").is_none()));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn an_agent_settles_a_line_with_the_request_the_user_read_and_changed() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 1500.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let harbour = add_a_repository(&mut harness, "harbour");
    write(&harbour, FILES);
    open_the_page(&mut harness, "harbour");
    open_the_setup(&mut harness);
    harness.click_on("setup:review");
    harness.click_on("setup-request");
    harness.press("ctrl-end space o k");
    show_whole(&mut harness, "setup-agent");

    // What was typed is there again when the line is, and nowhere else.
    harness.click_on("setup:areas");
    harness.click_on("setup:review");
    harness.click_on("setup-start");
    let asked = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        (prompt.text().to_owned(), prompt.program())
    });
    assert_eq!(asked.0, "review-rules");
    let request = asked.1.last().expect("it is asked something");
    assert!(request.starts_with("Write `.gypaete/review`"), "{request}");
    assert!(request.ends_with(" ok"), "{request}");
    harness.press("enter");
    harness.wait_for_window("it is started in its worktree", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.worktree == "review-rules" && tab.args.iter().any(|arg| arg == "--"))
    });
}

/// A program that stands for one of those a project can need.
fn stand_in(harness: &Harness, name: &str, does: &str) {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = harness.connector.runtime_dir.path().join("programs");
    std::fs::create_dir_all(&directory).expect("a directory");
    let program = directory.join(name);
    std::fs::write(&program, format!("#!/bin/sh\n{does}\n")).expect("written");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(program, runs).expect("it can run");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn gypaete_settles_a_line_by_itself_once_it_was_shown_what_it_does() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 1900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    // Nothing of it leaves this test: the program stands for another.
    stand_in(&harness, "gh", "exit 1");
    let harbour = add_a_repository(&mut harness, "harbour");
    git(&harbour, &["config", "user.name", "Test"]);
    git(&harbour, &["config", "user.email", "test@example.invalid"]);
    write(&harbour, FILES);
    open_the_page(&mut harness, "harbour");
    open_the_setup(&mut harness);

    harness.click_on("setup:online");
    assert!(super::project::is_drawn(&mut harness, "setup-direct"));
    show(&mut harness, "setup-online", WIDE_AND_NARROW);
    harness.resize(1160., 1900.);
    harness.click_on("setup-settle");
    harness.wait_for_window("what gh said is told", |window| {
        matches!(window.setup_settled(), Some((said, false)) if said.contains("not logged in"))
    });

    harness.click_on("setup:shared-instructions");
    show_whole(&mut harness, "setup-direct");
    harness.click_on("setup-settle");
    harness.wait_for_window("it is done in a worktree", |window| {
        let mut listed = window.worktrees.iter();
        matches!(window.setup_settled(), Some((_, true)))
            && listed.any(|one| one.name == "same-instructions")
    });
    harness.wait_for_window("the line leads to it", |window| {
        window.setup_under_way("shared-instructions") == "same-instructions"
    });
    show_whole(&mut harness, "setup-under-way");
    harness.click_on("setup-worktree");
    harness.wait_for_window("the worktree is shown", |window| {
        window.shows_place(&Place::new("harbour", "same-instructions"))
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_version_is_marked_once_the_user_agreed_to_what_is_shown() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let harbour = add_a_repository(&mut harness, "harbour");
    write(&harbour, FILES);
    let release = "on:\n  push:\n    tags: ['v*']\n";
    write(&harbour, &[(".github/workflows/release.yml", release)]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.invalid"),
    ] {
        git(&harbour, &["config", key, value]);
    }
    git(&harbour, &["tag", "v0.4.0"]);
    let hub = harbour.with_file_name("hub.git").display().to_string();
    git(&harbour, &["init", "--quiet", "--bare", &hub]);
    git(&harbour, &["remote", "add", "origin", &hub]);
    for (name, message) in [
        ("tides.js", "feat: the tides of the week on one page"),
        ("ferries.js", "fix: a ferry that is late is told as late"),
    ] {
        std::fs::write(harbour.join(name), "\n").expect("written");
        git(&harbour, &["add", "--all"]);
        git(&harbour, &["commit", "--quiet", "--message", message]);
    }
    let shown = |harness: &mut Harness, name: &'static str, push: bool| {
        harness.wait_for_window("this version can be marked", move |window| {
            window.version_can_be_marked(name, push)
        });
    };
    let tags = || git_says(&harbour, &["tag"]);

    // From the menu of the project, to where it is decided.
    harness.act(|window, native, cx| {
        let action = Action::NewVersion {
            repository: "harbour".to_owned(),
        };
        window.choose(action, native, cx);
    });
    shown(&mut harness, "v0.5.0", false);
    show(&mut harness, "setup-version", WIDE_AND_NARROW);
    show_whole(&mut harness, "setup-version-whole");
    assert_eq!(tags(), "v0.4.0");

    // Another name is another plan, and what was agreed to is agreed to
    // again.
    harness.click_on("version-push");
    shown(&mut harness, "v0.5.0", true);
    harness.click_on("version-name:v0.4.1");
    shown(&mut harness, "v0.4.1", false);
    harness.click_on("version-name");
    harness.press("ctrl-end backspace 0");
    harness.wait_for_window("one that is there cannot", |window| {
        window.version_trouble().contains("already")
    });
    assert!(harness.act_for(|window| window.drawn.at("version-mark").is_none()));
    harness.press("backspace 2");
    shown(&mut harness, "v0.4.2", false);
    // Enter only leaves the box.
    harness.press("enter");
    assert_eq!(tags(), "v0.4.0");

    harness.click_on("version-push");
    harness.click_on("version-mark");
    harness.wait_for_window("it is said", |window| {
        window.setup_settled() == Some(("v0.4.2 is marked, and is online.", true))
    });
    assert_eq!(tags(), "v0.4.0\nv0.4.2");
    let there = git_says(&harbour, &["ls-remote", "--tags", &hub]);
    assert!(there.contains("refs/tags/v0.4.2"), "{there}");
    show_whole(&mut harness, "setup-version-marked");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_wrote_can_be_kept_on_this_computer_only() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 1900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let harbour = add_a_repository(&mut harness, "harbour");
    write(&harbour, FILES);
    let rules = harbour.with_file_name("rules");
    let there = rules.display().to_string();
    git(
        &harbour,
        &["worktree", "add", "--quiet", "-b", "review-rules", &there],
    );
    std::fs::write(
        rules.join(".gypaete/review"),
        "A tide is never told without its harbour.\nHours are those of the harbour, not of the \
         reader.\n",
    )
    .expect("written");
    open_the_page(&mut harness, "harbour");
    open_the_setup(&mut harness);
    harness.click_on("setup:review");
    harness.wait_for_window("where it is written is told", |window| {
        window.setup_under_way("review") == "rules"
    });
    show_whole(&mut harness, "setup-keep");
    harness.click_on("setup-settle");
    wait_for_line(&mut harness, "review", SetupState::InPlace, false);
    harness.wait_for_window("it is done", |window| {
        window.setup_settled().is_some_and(|(_, done)| done)
    });
    assert!(!harbour.join(".gypaete/review").exists());
    show_whole(&mut harness, "setup-kept");
    // It can be stopped as well once the line is said not to be for this
    // project.
    harness.click_on("setup-skip");
    wait_for_line(&mut harness, "review", SetupState::InPlace, true);
    show_whole(&mut harness, "setup-kept-aside");
    harness.click_on("setup-settle");
    wait_for_line(&mut harness, "review", SetupState::Missing, true);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_history_is_looked_at_for_passwords_on_a_click_and_the_page_says_where_they_are() {
    let mut harness = Harness::start("printf one; cat");
    // The lines on passwords are the last ones.
    harness.resize(1160., 1900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.install_agent("claude");
    let harbour = add_a_repository(&mut harness, "harbour");
    write(&harbour, FILES);
    let scan = "#!/bin/sh\ngit log -m --name-only --format= \"$@\" | grep key | sort -u \
                | sed 's/$/:1: a key/' > .git/found\ncat .git/found\n[ ! -s .git/found ]\n";
    write_program(&harbour.join(".gypaete/scan"), scan);
    write(&harbour, &[("tides.key", "made up\n")]);
    open_the_page(&mut harness, "harbour");
    open_the_setup(&mut harness);
    wait_for_line(&mut harness, "scan", SetupState::InPlace, false);
    wait_for_line(&mut harness, "history", SetupState::Unknown, false);

    harness.click_on("setup:history");
    harness.draw();
    assert!(harness.act_for(|window| window.drawn.at("setup-places").is_none()));
    harness.click_on("setup-settle");
    wait_for_line(&mut harness, "history", SetupState::ToCorrect, false);
    harness.draw();
    assert!(harness.act_for(|window| window.drawn.at("setup-places").is_some()));
    // An agent can deal with it, once the user read what it is asked.
    assert!(harness.act_for(|window| window.drawn.at("setup-start").is_some()));
    show_whole(&mut harness, "setup-passwords");
}
