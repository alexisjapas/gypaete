//! Main branches that parted from those of the paired computers (ADR 0053),
//! as the window shows them and joins them. The paired computer is away: what
//! was fetched from it before is in the repository, where the daemon finds
//! it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gypaete_daemon::{Following, FromComputer, OtherComputers, PairedComputer, Source};

use super::*;

/// A paired computer called `desktop`, which does not answer.
struct Away;

impl OtherComputers for Away {
    fn watch(&self, told: Box<dyn Fn(Option<Vec<PairedComputer>>) + Send>) {
        told(Some(vec![PairedComputer {
            name: "desktop".to_owned(),
            closed: true,
            ..PairedComputer::default()
        }]));
    }

    fn follow(
        &self,
        _: &str,
        _: Box<dyn Fn(FromComputer) + Send + Sync>,
    ) -> Result<Box<dyn Following>, String> {
        Err("it is away".to_owned())
    }

    fn source(&self, _: &str, _: &str) -> Result<Source, String> {
        Err("it is away".to_owned())
    }
}

/// A repository `app` whose main branch has a commit that the one fetched
/// from `desktop` lacks, and the other way round. The line says so.
fn parted(check: Option<&str>) -> (Harness, PathBuf) {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1240., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    git(&app, &["config", "user.name", "Test"]);
    git(&app, &["config", "user.email", "test@example.invalid"]);
    let commit = |file: &str, words: &str| {
        git(&app, &["add", file]);
        git(&app, &["commit", "--quiet", "--message", words]);
    };
    if let Some(check) = check {
        write_program(&app.join(".gypaete/check"), check);
        commit(".gypaete", "check");
    }
    git(&app, &["checkout", "--quiet", "--detach"]);
    std::fs::write(app.join("there"), "there\n").expect("write a file");
    commit("there", "there");
    git(&app, &["update-ref", "refs/gypaete/desktop/main", "HEAD"]);
    git(&app, &["checkout", "--quiet", "main"]);
    std::fs::write(app.join("here"), "here\n").expect("write a file");
    commit("here", "here");

    // The daemon that knows the other computer.
    harness.stop_daemon();
    harness.wait_for_window("the window knows it is disconnected", |window| {
        window.disconnected().is_some()
    });
    let config = DaemonConfig {
        others: Some(Arc::new(Away)),
        ..daemon_config(&harness.connector)
    };
    harness.daemon = Some(Daemon::start(config).expect("the daemon starts"));
    // Any key asks to try again.
    harness.press("y");
    harness.wait_for_window("they parted", |window| {
        window.drawn.at("join:app").is_some()
    });
    harness.click_on(&place("app", ""));
    (harness, app)
}

fn has_both(app: &Path) -> bool {
    app.join("here").exists() && app.join("there").exists()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn main_branches_that_parted_are_joined_from_their_line() {
    let (mut harness, app) = parted(None);
    let words = harness.act_for(|window| window.mains_in_words(&Place::new("app", ""), &[]));
    let words = words.expect("the line says something").to_string();
    assert_eq!(words, "parted · 1 here, 1 on desktop");
    harness.picture("mains_parted");
    assert!(!has_both(&app));

    harness.click_on("join:app");
    harness.wait_for_window("it is said what was done", |window| {
        let mut notices = window.notices.iter();
        notices.any(|notice| {
            notice.title == "app: main branch of desktop" && notice.body.contains("No test ran")
        })
    });
    assert!(has_both(&app));
    harness.wait_for_window("there is nothing to join any more", |window| {
        window.drawn.at("join:app").is_none()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_tests_of_joined_main_branches_are_shown() {
    let (mut harness, app) = parted(Some("#!/bin/sh\necho no; exit 1\n"));
    harness.click_on("join:app");
    harness.wait_for_window("the page of the merge is shown", |window| {
        let merge = window.merge_at(&window.place);
        merge.is_some_and(|merge| merge.members[0].name == "main of desktop")
    });
    harness.wait_for_window("the tests failed", |window| {
        let merge = window.merge_at(&window.place);
        merge.is_some_and(|merge| matches!(merge.step, gypaete_client::TogetherStep::Failed(_)))
    });
    harness.picture("mains_joined_apart");
    assert!(!has_both(&app), "main has not moved");
    let words = harness.act_for(|window| window.words_of_join(&Place::new("app", "")));
    assert_eq!(words, None, "it is being joined");
}
