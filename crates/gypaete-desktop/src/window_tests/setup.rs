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
    harness.resize(1160., 900.);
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
