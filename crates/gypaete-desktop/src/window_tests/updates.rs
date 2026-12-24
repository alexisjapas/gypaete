//! The worktrees a merge made late, whose agents are asked one at a time to
//! take in what was merged (ADR 0033), as the window shows them.

use gypaete_client::{InWorktree, UpdateStep};
use gypaete_term::GridSize;

use super::*;

/// Shows the line Claude Code takes its requests on, always empty.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
stty raw -echo
rule='────────────────────────────────────────'
printf '\033[?2004h● The wheel scrolls the right way.\r\n\r\n%s\r\n❯ \r\n%s\033[4;3H' "$rule" "$rule"
exec cat >/dev/null
"#;

/// What is said of the update of a worktree of `app`.
fn step(window: &Workspace, name: &str) -> Option<UpdateStep> {
    let mut worktrees = window.worktrees.iter();
    let worktree = worktrees.find(|worktree| worktree.name == name)?;
    Some(worktree.update.as_ref()?.step.clone())
}

fn in_both_themes(harness: &mut Harness, name: &str) {
    for theme in ["light", "dark"] {
        harness.draw();
        harness.wait_for_marble();
        harness.picture(&format!("{name}_{theme}"));
        harness.act(|window, _, cx| window.switch_theme(cx));
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_a_merge_made_late_is_followed_helped_and_left_out() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    harness.run_programs_again_without_asking();
    add_a_repository(&mut harness, "app");
    let claude = harness.connector.runtime_dir.path().join("claude");
    write_program(&claude, FAKE_CLAUDE);

    let connect = |harness: &Harness| {
        let socket = harness.connector.runtime_dir.daemon_socket();
        Client::connect(&socket, "test", |_| {}).expect("connect to the daemon")
    };
    let client = connect(&harness);
    let mut made = Vec::new();
    for name in ["tarn", "ibex", "wren"] {
        let session = client
            .create_session(CreateSession {
                program: claude.to_string_lossy().into_owned(),
                cwd: "/".to_owned(),
                size: GridSize::new(80, 20),
                env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                worktree: Some(InWorktree {
                    repository: "app".to_owned(),
                    branch: name.to_owned(),
                    base: String::new(),
                }),
                ..CreateSession::default()
            })
            .expect("the agent starts");
        let path = std::path::PathBuf::from(&session.cwd);
        std::fs::write(path.join(name), "work\n").expect("write a file");
        git(&path, &["add", name]);
        git(&path, &["commit", "--quiet", "--message", name]);
        client
            .mark_ready(&session.cwd, "the wheel scrolls", Some(session.id.clone()))
            .expect("it is ready");
        harness.report(&session.id, AgentEvent::new(AgentEventKind::Started));
        made.push(session.id);
    }
    harness.wait_for_window("three are ready", |window| {
        let ready = window.worktrees.iter().filter(|known| {
            let readiness = known.readiness.as_ref();
            readiness.is_some_and(gypaete_client::Readiness::is_ready)
        });
        ready.count() == 3
    });

    let head = harness.act_for(|window| {
        let mut worktrees = window.worktrees.iter();
        let tarn = worktrees.find(|worktree| worktree.name == "tarn");
        tarn.expect("it is listed").head.clone()
    });
    client
        .merge_worktree("app", "tarn", &head, &made[..1], true)
        .expect("it is merged");
    // Shown while its agent is at work on something else, then asked.
    harness.wait_for_window("the next one is asked", |window| {
        step(window, "ibex") == Some(UpdateStep::Asked)
            && step(window, "wren") == Some(UpdateStep::After("ibex".to_owned()))
    });
    harness.click_on(&place("app", "ibex"));
    in_both_themes(&mut harness, "update_asked");

    // It ends its turn without being ready: it can be asked again.
    let turn = |harness: &mut Harness| {
        harness.report(&made[1], AgentEvent::new(AgentEventKind::TurnStarted));
        harness.wait_for_window("the agent works", |window| {
            window
                .sessions
                .iter()
                .any(|session| session.status == Status::Working)
        });
        harness.report(&made[1], AgentEvent::new(AgentEventKind::TurnEnded));
        harness.wait_for_window("nothing goes on", |window| {
            matches!(step(window, "ibex"), Some(UpdateStep::Blocked(_)))
        });
    };
    turn(&mut harness);
    in_both_themes(&mut harness, "update_blocked");
    harness.click_on("help-update");
    harness.wait_for_window("it is asked again", |window| {
        step(window, "ibex") == Some(UpdateStep::Asked)
    });

    // Left out, it lets the next one have its turn.
    harness.click_on("leave-out");
    harness.wait_for_window("the next one is asked", |window| {
        step(window, "ibex").is_none() && step(window, "wren") == Some(UpdateStep::Asked)
    });
    harness.right_click_on(&place("app", "ibex"));
    let ask = |name: &str| Action::AskToUpdate {
        repository: "app".to_owned(),
        worktree: name.to_owned(),
    };
    harness.wait_for_window("its menu offers to ask", |window| {
        let menu = window.menu.as_ref();
        menu.is_some_and(|menu| menu.actions.contains(&ask("ibex")))
    });
    harness.picture("update_menu");
    harness.press("escape");
    let asked = ask("ibex");
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("it has its turn after the other", |window| {
        step(window, "ibex") == Some(UpdateStep::After("wren".to_owned()))
    });
    in_both_themes(&mut harness, "update_after");
    harness.click_on("stop-updates");
    harness.wait_for_window("nothing is to be updated", |window| {
        step(window, "ibex").is_none() && step(window, "wren").is_none()
    });

    // Without its agent, nothing is started before the user says so.
    drop(client);
    harness.stop_everything();
    harness.start_daemon();
    harness.reopen_window();
    harness.resize(1100., 600.);
    harness.wait_for_window("the sessions are stopped", |window| {
        window.worktrees.len() == 3 && window.sessions.iter().all(|session| session.stopped)
    });
    let asked = ask("wren");
    harness.act(|window, w, cx| window.choose(asked, w, cx));
    harness.wait_for_window("its agent does not run", |window| {
        matches!(step(window, "wren"), Some(UpdateStep::Blocked(_)))
    });
    harness.click_on(&place("app", "wren"));
    in_both_themes(&mut harness, "update_stopped");
    harness.act(|window, _, _| assert!(window.sessions.iter().all(|session| session.stopped)));
    harness.click_on("help-update");
    harness.wait_for_window("its agent runs", |window| {
        window
            .sessions
            .iter()
            .any(|session| session.id == made[2] && !session.stopped)
    });
}
