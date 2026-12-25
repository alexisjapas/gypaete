//! The worktrees that are merged at once (ADR 0044), as the window shows
//! them and asks about them.

use std::path::PathBuf;

use gypaete_client::{Ask, Query, TogetherStep};

use super::*;
use crate::status::Mark;
use crate::workspace::Picks;

/// The folder where worktrees are put together, by the name the daemon
/// gives it.
const FOLDER: &str = "merging..together";

const COLORS: &str = "tab-agent-colors";
const ROUTE: &str = "route-requests";
const BLINKS: &str = "tray-eye-blinks";

/// A repository `app` with three worktrees that are ready, of which the
/// second conflicts with the first, and one where nothing was done.
struct Bench {
    harness: Harness,
    client: Client,
    app: PathBuf,
}

impl Bench {
    /// `check` is what the script that runs the tests does; there is none
    /// without it. `$OUT` is a directory that is in no working tree.
    fn new(check: Option<&str>) -> Self {
        let mut harness = Harness::start("printf one; cat");
        harness.resize(1240., 720.);
        harness.wait_until("the first session", |snapshot| {
            snapshot.row_text(0) == "one"
        });
        let app = add_a_repository(&mut harness, "app");
        git(&app, &["config", "user.name", "Test"]);
        git(&app, &["config", "user.email", "test@example.invalid"]);
        if let Some(check) = check {
            let out = harness.connector.runtime_dir.path().join("out");
            std::fs::create_dir_all(&out).expect("create a directory");
            let script = format!("#!/bin/sh\nOUT={}\n{check}\n", out.display());
            write_program(&app.join(".gypaete/check"), &script);
            git(&app, &["add", "."]);
            git(&app, &["commit", "--quiet", "--message", "check"]);
        }
        let socket = harness.connector.runtime_dir.daemon_socket();
        let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
        let mut bench = Self {
            harness,
            client,
            app,
        };
        bench.make(
            COLORS,
            "tabs",
            "the eye and the color of its agent on each tab",
        );
        bench.make(ROUTE, "tabs", "a request goes to the agent on its subject");
        bench.make(
            BLINKS,
            "tray",
            "the window is hidden from the menu of the icon",
        );
        bench.harness.click_on(&place("app", ""));
        bench
    }

    /// Makes a worktree with a commit that writes a file, says that it is
    /// ready, and leaves it without a session.
    fn make(&mut self, name: &str, file: &str, summary: &str) {
        let session = self
            .client
            .create_session(CreateSession {
                program: "cat".to_owned(),
                cwd: "/".to_owned(),
                env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
                worktree: Some(InWorktree {
                    repository: "app".to_owned(),
                    branch: name.to_owned(),
                    base: String::new(),
                }),
                ..CreateSession::default()
            })
            .expect("the session starts");
        let path = PathBuf::from(&session.cwd);
        std::fs::write(path.join(file), format!("{name}\n")).expect("write a file");
        git(&path, &["add", file]);
        git(&path, &["commit", "--quiet", "--message", summary]);
        self.client
            .mark_ready(&session.cwd, summary, None)
            .expect("it is ready");
        self.client.close_session(&session.id).expect("it closes");
        let place = Place::new("app", name);
        self.harness.wait_for_window("it is ready", |window| {
            window.end_of(&place) == Some(End::Ready)
                && !window.sessions.iter().any(|session| place.holds(session))
        });
    }

    /// Opens the changes of a worktree, as the user does.
    fn review(&mut self, name: &str) {
        let place = Place::new("app", name);
        let of = place.clone();
        self.harness
            .act(move |window, w, cx| window.open_review(&of, w, cx));
        self.harness
            .wait_for_window("its changes were opened", |window| {
                !window.to_review(&place)
            });
        self.harness
            .act(|window, w, cx| window.toggle_review(w, cx));
    }

    fn review_all(&mut self) {
        for name in [COLORS, ROUTE, BLINKS] {
            self.review(name);
        }
        self.harness.click_on(&super::place("app", ""));
        self.wait_for_the_button();
    }

    fn wait_for_the_button(&mut self) {
        self.harness.wait_for_window("two go together", |window| {
            window.drawn.at("together:app").is_some()
        });
    }

    fn picks(&mut self) -> Picks {
        self.harness.act_for(|window| match &window.said {
            Some(Said::Together(picks)) => (**picks).clone(),
            other => panic!("nothing is asked about several worktrees: {other:?}"),
        })
    }

    /// The names of those whose box is ticked, whether they can go or not.
    fn wanted(&mut self) -> Vec<String> {
        let rows = self.picks().rows;
        let wanted = rows.into_iter().filter(|pick| pick.wanted);
        wanted.map(|pick| pick.name).collect()
    }

    fn wait_for(&mut self, what: &str, is_it: impl Fn(&TogetherStep) -> bool) {
        self.harness.wait_for_window(what, |window| {
            let mut merges = window
                .worktrees
                .iter()
                .filter_map(|known| known.together.as_ref());
            merges.any(|merge| is_it(&merge.step))
        });
    }

    /// Asks for the merge, and agrees to it once that can be.
    fn merge(&mut self) {
        self.harness.click_on("together:app");
        self.harness
            .wait_for_window("it can be agreed to", |window| {
                window.said.is_some() && window.can_agree()
            });
        self.harness.press("enter");
    }

    fn in_both_themes(&mut self, name: &str) {
        // Marble takes a while, and only who keeps the pictures looks at it.
        if std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_none() {
            return;
        }
        for theme in ["light", "dark"] {
            self.harness.draw();
            self.harness.wait_for_marble();
            self.harness.picture(&format!("{name}_{theme}"));
            self.harness.act(|window, _, cx| window.switch_theme(cx));
        }
    }

    fn let_go(&self) {
        let out = self.harness.connector.runtime_dir.path().join("out");
        std::fs::write(out.join("go"), "").expect("write a file");
    }

    fn titles(&mut self) -> Vec<String> {
        self.harness.act_for(|window| {
            let notices = window.notices.iter();
            notices.map(|notice| notice.title.clone()).collect()
        })
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn worktrees_that_go_together_are_shown_asked_about_and_merged_at_once() {
    let check = "echo building app-tests...\nwhile [ ! -e $OUT/go ]; do sleep 0.01; done";
    let mut bench = Bench::new(Some(check));
    // One that was reviewed goes with nobody.
    bench.review(COLORS);
    bench.harness.draw();
    assert!(
        bench
            .harness
            .act_for(|window| window.drawn.at("together:app").is_none())
    );
    bench.review(BLINKS);
    bench.wait_for_the_button();
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it is asked", |window| window.said.is_some());
    // The other one is there, and is to be reviewed first.
    assert_eq!(bench.wanted(), [COLORS, BLINKS]);
    bench.in_both_themes("together_asked_unreviewed");
    bench.harness.press("escape");
    bench
        .harness
        .wait_for_window("nothing is asked", |window| window.said.is_none());

    bench.review_all();
    bench.in_both_themes("together_shown");
    let at = bench.harness.middle_of_part("together:app");
    bench
        .harness
        .dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
    bench.harness.draw();
    bench.harness.picture("together_under_the_pointer");

    // The first one keeps the second out, until it is unticked.
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| window.can_agree());
    assert_eq!(bench.wanted(), [COLORS, ROUTE, BLINKS]);
    bench.in_both_themes("together_asked");
    bench.harness.click_on(&format!("pick:{COLORS}"));
    bench
        .harness
        .wait_for_window("the daemon answered", |window| window.can_agree());
    assert_eq!(bench.wanted(), [ROUTE, BLINKS]);
    bench.harness.picture("together_asked_unticked");
    // With the keys too: down to the first box, and Space.
    bench.harness.press("down");
    bench.harness.press("space");
    assert_eq!(bench.wanted(), [COLORS, ROUTE, BLINKS]);
    // Space is for the branches when no arrow was used.
    bench.harness.press("up");
    bench.harness.press("space");
    assert!(!bench.picks().delete_branches);
    bench.harness.press("space");
    assert!(bench.picks().delete_branches);
    bench
        .harness
        .wait_for_window("the daemon answered", |window| window.can_agree());
    bench.harness.press("enter");

    // Its page is shown, with the tests.
    let folder = Place::new("app", FOLDER);
    bench
        .harness
        .wait_for_window("the merge is shown", |window| {
            window.place == folder && window.selected().is_some()
        });
    bench.wait_for("the tests run", |step| *step == TogetherStep::Testing);
    bench.harness.wait_until("what they print", |snapshot| {
        snapshot.text().contains("building")
    });
    let rows = bench.harness.rows();
    let listed: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Worktree(line) => Some(line.place.worktree.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(listed, ["", FOLDER, COLORS, ROUTE, BLINKS]);
    // Nothing else is merged meanwhile.
    for name in [COLORS, ROUTE, BLINKS] {
        let button = format!("end:{}", place("app", name));
        assert!(
            bench
                .harness
                .act_for(|window| window.drawn.at(&button).is_none())
        );
    }
    bench.in_both_themes("together_testing");

    bench.let_go();
    bench.harness.wait_for_window("they are merged", |window| {
        window.worktrees.len() == 2 && window.place == Place::new("app", "")
    });
    bench.harness.wait_for_window("it is said", |window| {
        let last = window.notices.last();
        last.is_some_and(|notice| notice.title == "2 merged into main")
    });
    assert!(bench.app.join("tabs").exists() && bench.app.join("tray").exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_repairs_is_reviewed_before_it_is_merged() {
    let check = "test -f fixed && exit\necho 'test the_menu_says_hide ... FAILED'\nexit 1";
    let mut bench = Bench::new(Some(check));
    bench.harness.install_agent("claude");
    bench.review_all();
    bench.merge();
    bench.wait_for("the tests fail", |step| {
        matches!(step, TogetherStep::Failed(_))
    });
    bench
        .harness
        .wait_for_window("its page is shown", |window| {
            window.drawn.at("next-step").is_some()
        });
    bench.in_both_themes("together_failed");

    // The agents of the tests are where only they look.
    let agents = bench.harness.connector.agents_path.clone();
    let path = format!(
        "{}:{}",
        agents.expect("a path"),
        std::env::var("PATH").expect("a PATH")
    );
    let session = bench
        .client
        .together(
            "app",
            gypaete_client::TogetherRequest::Repair(gypaete_client::StartSession {
                env: vec![("PATH".to_owned(), path)],
                ..Default::default()
            }),
        )
        .expect("an agent is asked")
        .expect("it has a session");
    bench.wait_for("it repairs", |step| *step == TogetherStep::Repairing);
    bench
        .harness
        .report(&session.id, AgentEvent::new(AgentEventKind::TurnStarted));
    bench.in_both_themes("together_repairing");

    // What it did is thrown away only once that was agreed to.
    bench.harness.click_on("give-up");
    bench.harness.wait_for_window("it is asked", |window| {
        matches!(&window.said, Some(Said::GivingUp { .. }))
    });
    bench.harness.picture("together_giving_up");
    bench.harness.press("escape");

    let folder = PathBuf::from(&session.cwd);
    std::fs::write(folder.join("fixed"), "yes\n").expect("write a file");
    git(&folder, &["add", "fixed"]);
    git(&folder, &["commit", "--quiet", "--message", "fix"]);
    bench
        .client
        .mark_ready(&session.cwd, "the menu says it", Some(session.id.clone()))
        .expect("it is taken in");
    bench.harness.report(
        &session.id,
        AgentEvent::new(AgentEventKind::TurnEnded).detail("I kept both, and the tests pass."),
    );
    bench.wait_for("the tests pass", |step| {
        matches!(step, TogetherStep::Passed(_))
    });
    bench.in_both_themes("together_fixed");
    assert!(!bench.app.join("fixed").exists());

    // The button opens what was repaired, and merges only then.
    bench.harness.click_on("next-step");
    bench
        .harness
        .wait_for_window("the repair is shown", |window| window.review().is_some());
    let place = Place::new("app", FOLDER);
    bench
        .harness
        .wait_for_window("it was opened", |window| !window.is_unreviewed(&place));
    bench.in_both_themes("together_reviewed");
    assert!(!bench.app.join("fixed").exists());
    bench.harness.click_on("next-step");
    bench.harness.wait_for_window("they are merged", |window| {
        window.worktrees.len() == 2 && window.place == Place::new("app", "")
    });
    assert!(bench.app.join("fixed").exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repository_that_does_not_say_how_it_is_tested_is_told_so() {
    let mut bench = Bench::new(None);
    bench.review_all();
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| window.can_agree());
    bench.in_both_themes("together_without_check");
    // One alone needs no script: it is merged as from its own line.
    bench.harness.click_on(&format!("pick:{BLINKS}"));
    bench
        .harness
        .wait_for_window("the daemon answered", |window| window.can_agree());
    bench.harness.picture("together_one_left");
    bench.harness.press("enter");
    bench.harness.wait_for_window("it is merged", |window| {
        !window.worktrees.iter().any(|known| known.name == COLORS)
    });
    assert!(bench.app.join("tabs").exists());
    assert!(!bench.app.join("tray").exists());
    assert!(bench.titles().is_empty());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_question_is_shown_before_what_a_worktree_conflicts_with() {
    let mut bench = Bench::new(Some("exit 0"));
    bench.review_all();
    let route = Place::new("app", ROUTE);
    let says = |bench: &mut Bench, words: &str| {
        let words = words.to_owned();
        bench.harness.wait_for_window("the line says it", |window| {
            let (_, told) = window.told_of(&route);
            told.is_some_and(|told| told.starts_with(&words))
        });
    };
    says(&mut bench, "ready to merge · conflicts with");

    let session = bench
        .client
        .create_session(CreateSession {
            program: "cat".to_owned(),
            cwd: "/".to_owned(),
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: ROUTE.to_owned(),
                base: String::new(),
            }),
            ..CreateSession::default()
        })
        .expect("the session starts");
    let ask = Ask {
        title: "Which name?".to_owned(),
        context: "It has two.".to_owned(),
        queries: vec![Query {
            choices: vec!["This one".to_owned(), "That one".to_owned()],
            ..Query::default()
        }],
        document: None,
    };
    bench.client.ask(&session.id, ask).expect("it is asked");
    says(&mut bench, "asks · Which name?");
    let (mark, _) = bench.harness.act_for(|window| window.told_of(&route));
    assert_eq!(mark, Some(Mark::Waiting));
    // It still goes with nobody, and the others with each other.
    bench.wait_for_the_button();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_main_moved_on_from_is_still_merged_from_its_line() {
    let mut bench = Bench::new(Some("test -f tray && test -f notes"));
    bench.review(BLINKS);
    // Main moves on with git alone, with nothing the worktree has.
    std::fs::write(bench.app.join("notes"), "docs\n").expect("write a file");
    git(&bench.app, &["add", "notes"]);
    git(&bench.app, &["commit", "--quiet", "--message", "docs"]);
    bench
        .harness
        .act(|window, w, cx| window.list_worktrees(w, cx));
    let blinks = Place::new("app", BLINKS);
    bench.harness.wait_for_window("it is late", |window| {
        let mut known = window.worktrees.iter();
        let known = known.find(|known| known.name == BLINKS);
        known
            .and_then(|known| known.readiness.as_ref())
            .is_some_and(|readiness| readiness.behind == 1)
    });
    // It is still ready, and nothing says otherwise.
    let (_, told) = bench.harness.act_for(|window| window.told_of(&blinks));
    let told = told.unwrap_or_default();
    assert!(told.starts_with("ready to merge"), "{told}");
    assert!(
        bench
            .harness
            .act_for(|window| window.end_of(&blinks) == Some(End::Ready))
    );
    bench
        .harness
        .click_on(&format!("end:{}", place("app", BLINKS)));
    bench
        .harness
        .wait_for_window("it is asked", |window| window.can_agree());
    bench.in_both_themes("late_but_ready_asked");
    bench.harness.press("enter");
    // Tested with what main got, then merged.
    bench.harness.wait_for_window("it is merged", |window| {
        !window.worktrees.iter().any(|known| known.name == BLINKS)
            && window.place == Place::new("app", "")
    });
    assert!(bench.app.join("tray").exists() && bench.app.join("notes").exists());
}
