//! The review of the work of a worktree by an agent that did not write it
//! (ADR 0058), as the window shows it: on the line of the worktree, and in
//! the question that merges it.

use gypaete_client::{Asked, InWorktree, Outcome, Point, Review, SessionInfo, Verdict};
use gypaete_term::GridSize;

use crate::status;

use super::*;

/// Shows the line Claude Code takes its requests on, always empty.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
stty raw -echo
rule='────────────────────────────────────────'
printf '\033[?2004h● The wheel scrolls.\r\n\r\n%s\r\n❯ \r\n%s\033[4;3H' "$rule" "$rule"
exec cat >/dev/null
"#;

fn line_of(harness: &mut Harness, name: &str) -> String {
    harness.act_for(|window| {
        let tabs: Vec<&SessionInfo> = (window.sessions.iter())
            .filter(|tab| tab.repository == "app" && tab.worktree == name)
            .collect();
        let mut worktrees = window.worktrees.iter();
        let worktree = worktrees.find(|known| known.repository == "app" && known.name == name);
        let readiness = worktree.and_then(|known| known.readiness.as_ref());
        status::of_line(&tabs, readiness).map_or_else(String::new, |badge| badge.text.to_string())
    })
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_line_and_the_merge_say_what_its_reviewer_found() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 640.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    let claude = harness.connector.runtime_dir.path().join("claude");
    write_program(&claude, FAKE_CLAUDE);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    let author = client
        .create_session(CreateSession {
            program: claude.to_string_lossy().into_owned(),
            cwd: "/".to_owned(),
            size: GridSize::new(80, 20),
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: "fix".to_owned(),
                base: String::new(),
            }),
            ..CreateSession::default()
        })
        .expect("the agent starts");
    let path = std::path::PathBuf::from(&author.cwd);
    std::fs::write(path.join("wheel"), "scrolls\n").expect("write a file");
    git(&path, &["add", "wheel"]);
    git(&path, &["commit", "--quiet", "--message", "Scroll"]);
    harness.report(&author.id, AgentEvent::new(AgentEventKind::Started));
    client
        .mark_ready(&author.cwd, "the wheel scrolls", Some(author.id.clone()))
        .expect("it is ready");
    harness.wait_for_window("its reviewer reads it", |window| {
        window.sessions.iter().any(SessionInfo::is_reviewer)
            && window.worktrees.iter().any(|known| {
                known
                    .readiness
                    .as_ref()
                    .is_some_and(|ready| ready.review.is_some())
            })
    });
    // Its reviewer at work holds nothing back.
    let reviewer = harness.act_for(|window| {
        let reviewer = window.sessions.iter().find(|tab| tab.is_reviewer());
        reviewer.expect("it is listed").id.clone()
    });
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.wait_for_window("it works", |window| {
        window
            .sessions
            .iter()
            .any(|tab| tab.id == reviewer && tab.status == Status::Working)
    });
    assert_eq!(
        line_of(&mut harness, "fix"),
        "ready · being reviewed · the wheel scrolls"
    );
    let fix = Place::new("app", "fix");
    assert!(harness.act_for(|window| window.end_of(&fix) == Some(End::Ready)));
    harness.click_on(&format!("end:{}", place("app", "fix")));
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    harness.draw();
    harness.picture("reviewer_at_work_light");
    harness.press("escape");

    let verdict = Verdict {
        outcome: Outcome::Blocking,
        does: "The wheel scrolls the terminal.".to_owned(),
        asked: Asked::Partly,
        missing: "the touchpad does not scroll".to_owned(),
        points: vec![Point {
            blocking: true,
            what: "Scrolling down moves the text down.".to_owned(),
            ..Point::default()
        }],
        ..Verdict::default()
    };
    // The author is not told: it is not Claude Code that ends its turn.
    client.reviewed(&reviewer, verdict).expect("it is taken");
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("its points went to its author", |window| {
        window.worktrees.iter().any(|known| {
            let review = known
                .readiness
                .as_ref()
                .and_then(|ready| ready.review.as_ref());
            review.is_some_and(|review| review.verdict.is_some())
        })
    });
    harness.report(&author.id, AgentEvent::new(AgentEventKind::TurnStarted));
    harness.report(&author.id, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it is over", |window| {
        window.worktrees.iter().any(|known| {
            let review = known
                .readiness
                .as_ref()
                .and_then(|ready| ready.review.as_ref());
            review.is_some_and(Review::is_over)
        })
    });
    assert_eq!(
        line_of(&mut harness, "fix"),
        "reviewed · 1 point open · the wheel scrolls"
    );
    harness.click_on(&format!("end:{}", place("app", "fix")));
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    harness.draw();
    harness.picture("reviewer_found_light");
}
