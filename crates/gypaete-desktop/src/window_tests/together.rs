//! The worktrees that are merged at once (ADR 0044), as the window shows
//! them and asks about them.

use std::path::PathBuf;

use gypaete_client::{Ask, Asked, Outcome, Query, QuestionChange, TogetherStep, Verdict};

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
        let mut bench = Self::empty(check);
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

    /// The same, without a worktree.
    fn empty(check: Option<&str>) -> Self {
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
        Self {
            harness,
            client,
            app,
        }
    }

    /// Makes a worktree with a commit that writes a file, says that it is
    /// ready, and leaves it without a session.
    fn make(&mut self, name: &str, file: &str, summary: &str) {
        self.make_files(name, &[file], summary);
    }

    /// The same, with several files.
    fn make_files(&mut self, name: &str, files: &[&str], summary: &str) {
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
        for file in files {
            std::fs::write(path.join(file), format!("{name}\n")).expect("write a file");
            git(&path, &["add", file]);
        }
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

    /// Shows the main working tree, and waits for the button that merges
    /// them together: nothing has to be opened first (ADR 0055).
    fn show_the_button(&mut self) {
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
    // Nothing has to be opened first (ADR 0055): two that go together are
    // enough.
    bench.harness.click_on(&place("app", ""));
    bench.wait_for_the_button();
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
    // The one that conflicts goes after, once its agent resolved it, unless
    // the box is unticked (ADR 0056).
    assert!(bench.picks().carry_on);
    bench.harness.click_on("carry");
    assert!(!bench.picks().carry_on);
    bench.harness.picture("together_asked_without_carrying_on");
    bench.harness.click_on("carry");
    assert!(bench.picks().carry_on);
    bench.harness.click_on(&format!("pick:{COLORS}"));
    bench
        .harness
        .wait_for_window("the daemon answered", |window| window.can_agree());
    assert_eq!(bench.wanted(), [ROUTE, BLINKS]);
    bench.harness.picture("together_asked_unticked");
    // Its changes are a click away, and the question comes back as it was
    // left.
    bench.harness.click_on(&format!("changes:{BLINKS}"));
    let blinks = Place::new("app", BLINKS);
    bench
        .harness
        .wait_for_window("its changes are shown", |window| {
            window.said.is_none() && window.place == blinks && window.review().is_some()
        });
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| window.can_agree());
    assert_eq!(bench.wanted(), [ROUTE, BLINKS]);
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
    assert_eq!(listed, ["", FOLDER, COLORS, BLINKS, ROUTE]);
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
fn the_most_go_together_and_those_that_all_conflict_go_one_after_the_other() {
    // As on 2026-12-25: the first conflicts with each of two that go
    // together, and nothing was offered.
    let first = "review-in-words";
    let mut bench = Bench::empty(Some("exit 0"));
    bench.make_files(first, &["zoom", "tile"], "the review in words");
    bench.make("zoom", "zoom", "the zoom");
    bench.harness.click_on(&place("app", ""));
    let says = |bench: &mut Bench, name: &str, words: &str| {
        let (place, words) = (Place::new("app", name), words.to_owned());
        bench.harness.wait_for_window("the line says it", |window| {
            let (_, told) = window.told_of(&place);
            told.is_some_and(|told| told == words)
        });
    };
    // Two that conflict: the line says why, and the button merges them one
    // after the other (ADR 0063).
    says(
        &mut bench,
        "zoom",
        &format!("ready to merge · conflicts with {first}"),
    );
    bench.show_the_button();
    let main = Place::new("app", "");
    let words = bench.harness.act_for(|window| window.words_of_group(&main));
    assert_eq!(words.as_deref(), Some("Merge 2 one after the other"));
    bench.in_both_themes("together_in_turn");
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| {
            window.said.is_some() && window.can_agree()
        });
    assert_eq!(bench.wanted(), [first, "zoom"]);
    assert!(bench.picks().carry_on);
    bench.in_both_themes("together_in_turn_asked");
    bench.harness.click_on("refuse");
    bench
        .harness
        .wait_for_window("nothing is asked", |window| window.said.is_none());

    // A third that goes with the second: those two go, though the first
    // comes before them.
    bench.make("proposal-in-its-tile", "tile", "the proposal in its tile");
    bench.harness.wait_for_window("two go together", |window| {
        window.words_of_group(&main).as_deref() == Some("Merge 2 together")
    });
    let group = bench.harness.act_for(|window| {
        let group = window.group_of("app").unwrap_or_default();
        group.into_iter().map(str::to_owned).collect::<Vec<_>>()
    });
    assert_eq!(group, ["zoom", "proposal-in-its-tile"]);
    says(&mut bench, first, "ready to merge · conflicts with zoom");
    bench.merge();
    bench.harness.wait_for_window("they are merged", |window| {
        let last = window.notices.last();
        last.is_some_and(|notice| notice.title == "2 merged into main")
    });
    assert!(bench.app.join("zoom").exists() && bench.app.join("tile").exists());
}

/// A merge whose tests failed and were repaired, and which a reviewer reads:
/// the session of the agent that repaired, and that of the reviewer.
fn repaired() -> (Bench, SessionId, SessionId) {
    let check = "test -f fixed && exit\necho 'test the_menu_says_hide ... FAILED'\nexit 1";
    let mut bench = Bench::new(Some(check));
    bench.harness.install_agent("claude");
    bench.show_the_button();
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
    bench.wait_for("it is reviewed", |step| *step == TogetherStep::Reviewing);
    let reviewer = |window: &Workspace| {
        let mut tabs = window.sessions.iter();
        let found = tabs.find(|tab| tab.is_reviewer() && tab.worktree == FOLDER);
        found.map(|tab| tab.id.clone())
    };
    bench
        .harness
        .wait_for_window("its reviewer is there", |window| reviewer(window).is_some());
    let reviewer = bench.harness.act_for(|window| reviewer(window));
    (bench, session.id, reviewer.expect("it is there"))
}

/// What the reviewer of a repair found, with a point that blocks or not.
fn found(blocking: bool) -> Verdict {
    Verdict {
        outcome: if blocking {
            Outcome::Blocking
        } else {
            Outcome::Clear
        },
        does: "The menu says Hide again, and the colors stay.".to_owned(),
        asked: Asked::Yes,
        points: vec![gypaete_client::Point {
            blocking,
            what: "The menu says Hide where nothing can be hidden.".to_owned(),
            ..gypaete_client::Point::default()
        }],
        ..Verdict::default()
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repair_that_its_reviewer_cleared_is_merged_without_being_read() {
    let (mut bench, _, reviewer) = repaired();
    bench.in_both_themes("together_repair_being_reviewed");
    bench
        .client
        .reviewed(&reviewer, found(false))
        .expect("it is taken");
    bench.wait_for("the user is asked", |step| {
        matches!(step, TogetherStep::Passed(_))
    });
    bench
        .harness
        .wait_for_window("what it found is shown", |window| {
            window.drawn.at("found-of-the-repair").is_some()
        });
    bench.in_both_themes("together_repair_cleared");
    assert!(!bench.app.join("fixed").exists());
    bench.harness.click_on("next-step");
    bench.harness.wait_for_window("they are merged", |window| {
        window.worktrees.len() == 2 && window.place == Place::new("app", "")
    });
    assert!(bench.app.join("fixed").exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_blocks_in_a_repair_is_shown_and_the_repair_is_read_first() {
    let (mut bench, agent, reviewer) = repaired();
    // The agent that repaired is gone: its points are for the user.
    bench.client.close_session(&agent).expect("it is closed");
    bench
        .client
        .reviewed(&reviewer, found(true))
        .expect("it is taken");
    bench.wait_for("the user is asked", |step| {
        matches!(step, TogetherStep::Passed(_))
    });
    bench
        .harness
        .wait_for_window("what it found is shown", |window| {
            window.drawn.at("found-of-the-repair").is_some()
        });
    bench.in_both_themes("together_repair_with_a_point");
    bench.harness.click_on("next-step");
    bench
        .harness
        .wait_for_window("the repair is shown", |window| window.review().is_some());
    assert!(!bench.app.join("fixed").exists());
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_repairs_is_read_by_the_user_when_nobody_reviewed_it() {
    let (mut bench, _, reviewer) = repaired();
    bench.client.close_session(&reviewer).expect("it is closed");
    bench.wait_for("the user is asked", |step| {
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
    bench.show_the_button();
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
    bench.show_the_button();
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
        replaces: None,
    };
    bench.client.ask(&session.id, ask).expect("it is asked");
    says(&mut bench, "ready, but waits for your answer · Which name?");
    let (mark, _) = bench.harness.act_for(|window| window.told_of(&route));
    assert_eq!(mark, Some(Mark::Waiting));
    // It still goes with nobody, and the others with each other.
    bench.wait_for_the_button();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_main_moved_on_from_is_still_merged_from_its_line() {
    let mut bench = Bench::new(Some("test -f tray && test -f notes"));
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
    // It is still ready, and nothing says otherwise: its merge is in
    // nobody's way.
    let (_, told) = bench.harness.act_for(|window| window.told_of(&blinks));
    let told = told.unwrap_or_default();
    assert!(told.starts_with("in nobody's way"), "{told}");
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

/// A worktree that is not ready, and is not merged with the others.
const NOTES: &str = "release-notes";

impl Bench {
    /// The worktrees of the list, from the top, with whether each is drawn
    /// under the line of a merge.
    fn listed(&mut self) -> Vec<(String, bool)> {
        let rows = self.harness.rows();
        let lines = rows.into_iter().filter_map(|row| match row {
            Row::Worktree(line) if line.place.is_attached() => Some(line),
            _ => None,
        });
        let under = |line: &Line| line.merge.is_some_and(|merge| !merge.folder);
        lines
            .map(|line| (line.place.worktree.clone(), under(&line)))
            .collect()
    }

    /// Merges the three, of which the first two go, and waits for the
    /// tests to run.
    fn merge_and_wait(&mut self) {
        self.show_the_button();
        self.merge();
        self.wait_for("the tests run", |step| *step == TogetherStep::Testing);
        let folder = Place::new("app", FOLDER);
        self.harness
            .wait_for_window("the merge is shown", |window| window.place == folder);
    }

    /// What the line of a worktree says.
    fn says(&mut self, name: &str) -> Option<String> {
        let place = Place::new("app", name);
        self.harness.act_for(|window| window.told_of(&place).1)
    }

    /// Where a worktree is.
    fn path_of(&mut self, name: &str) -> PathBuf {
        let path = self.harness.act_for(|window| {
            let mut known = window.worktrees.iter();
            known
                .find(|known| known.name == name)
                .map(|known| known.path.clone())
        });
        PathBuf::from(path.expect("it is listed"))
    }
}

/// The names, each under the merge or not.
fn listed(names: &[(&str, bool)]) -> Vec<(String, bool)> {
    let names = names.iter();
    names
        .map(|(name, under)| ((*name).to_owned(), *under))
        .collect()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_worktrees_of_a_merge_are_drawn_under_it_and_go_with_it() {
    let check = "echo building app-tests...\nwhile [ ! -e $OUT/go ]; do sleep 0.01; done";
    let mut bench = Bench::new(Some(check));
    bench.merge_and_wait();
    assert_eq!(
        bench.listed(),
        listed(&[
            (FOLDER, false),
            (COLORS, true),
            (BLINKS, true),
            (ROUTE, false)
        ])
    );
    // The line of the merge does not name them again, and each says what it
    // brings.
    assert_eq!(bench.says(FOLDER), None);
    assert_eq!(
        bench.says(BLINKS).as_deref(),
        Some("the window is hidden from the menu of the icon")
    );
    bench.in_both_themes("together_under_the_merge");
    // They are still there to be looked at.
    bench.harness.click_on(&place("app", BLINKS));
    let blinks = Place::new("app", BLINKS);
    bench
        .harness
        .wait_for_window("it is shown", |window| window.place == blinks);
    bench.in_both_themes("together_under_the_merge_shown");

    // One that gets a commit meanwhile is merged as it was, and stays.
    let path = bench.path_of(BLINKS);
    std::fs::write(path.join("later"), "later\n").expect("write a file");
    git(&path, &["add", "later"]);
    git(&path, &["commit", "--quiet", "--message", "later"]);
    bench
        .harness
        .act(|window, w, cx| window.list_worktrees(w, cx));
    bench.let_go();
    bench.harness.wait_for_window("they are merged", |window| {
        window
            .worktrees
            .iter()
            .all(|known| known.together.is_none())
            && !window.worktrees.iter().any(|known| known.name == COLORS)
    });
    // It is back at its place, after the one that stayed out.
    assert_eq!(bench.listed(), listed(&[(ROUTE, false), (BLINKS, false)]));
    bench.in_both_themes("together_merged_one_stays");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_worktrees_of_a_merge_that_fails_are_back_at_their_place_when_it_is_given_up() {
    let check = "while [ ! -e $OUT/go ]; do sleep 0.01; done\necho 'test it ... FAILED'\nexit 1";
    let mut bench = Bench::new(Some(check));
    bench.merge_and_wait();
    bench.let_go();
    bench.wait_for("the tests fail", |step| {
        matches!(step, TogetherStep::Failed(_))
    });
    // They stay under it while it can still be repaired.
    assert_eq!(
        bench.listed(),
        listed(&[
            (FOLDER, false),
            (COLORS, true),
            (BLINKS, true),
            (ROUTE, false)
        ])
    );
    assert_eq!(bench.says(FOLDER).as_deref(), Some("the tests failed"));
    bench.in_both_themes("together_under_the_merge_failed");
    bench.harness.click_on("give-up");
    bench.harness.wait_for_window("it is given up", |window| {
        window
            .worktrees
            .iter()
            .all(|known| known.together.is_none())
    });
    assert_eq!(
        bench.listed(),
        listed(&[(COLORS, false), (ROUTE, false), (BLINKS, false)])
    );
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_folded_list_shows_the_worktrees_of_a_merge_after_it() {
    let check = "while [ ! -e $OUT/go ]; do sleep 0.01; done";
    let mut bench = Bench::new(Some(check));
    bench.merge_and_wait();
    bench.harness.act(|window, _, cx| window.toggle_list(cx));
    bench
        .harness
        .wait_for_window("the list is folded", |window| window.panel.folded);
    // In the same order as when it is wide.
    let drawn = |bench: &mut Bench, name: &str| {
        let part = place("app", name);
        bench.harness.middle_of_part(&part)
    };
    let cells: Vec<_> = [FOLDER, COLORS, BLINKS, ROUTE]
        .into_iter()
        .map(|name| drawn(&mut bench, name))
        .collect();
    let at = |point: &Point<Pixels>| (point.y, point.x);
    assert!(cells.windows(2).all(|two| at(&two[0]) < at(&two[1])));
    bench.in_both_themes("together_under_the_merge_folded");
    bench.let_go();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_is_dragged_past_a_merge_and_those_it_puts_together_are_not() {
    let check = "while [ ! -e $OUT/go ]; do sleep 0.01; done";
    let mut bench = Bench::new(Some(check));
    // It conflicts with the first: it stays out of the merge.
    bench.make(NOTES, "tabs", "what changed");
    bench.merge_and_wait();
    assert_eq!(
        bench.listed(),
        listed(&[
            (FOLDER, false),
            (COLORS, true),
            (BLINKS, true),
            (ROUTE, false),
            (NOTES, false)
        ])
    );
    // One of the merge has no place to be dragged to meanwhile.
    let from = bench.harness.middle_of_part(&place("app", COLORS));
    let to = bench.harness.middle_of_part(&place("app", NOTES));
    bench.harness.hold(from, to);
    assert!(
        !bench
            .harness
            .act_for(|window| window.would_land_somewhere())
    );
    bench.harness.release_button_at(to);
    // Another one dropped on the merge goes first of those that are not in
    // it.
    let from = bench.harness.middle_of_part(&place("app", NOTES));
    let to = bench.harness.middle_of_part(&place("app", FOLDER));
    bench.harness.hold(from, to);
    assert!(
        bench
            .harness
            .act_for(|window| window.would_land_somewhere())
    );
    bench.harness.release_button_at(to);
    bench.harness.draw();
    assert_eq!(
        bench.listed(),
        listed(&[
            (FOLDER, false),
            (COLORS, true),
            (BLINKS, true),
            (NOTES, false),
            (ROUTE, false)
        ])
    );
    // And it is there once the merge is given up.
    bench.harness.click_on("give-up");
    bench.harness.wait_for_window("it is given up", |window| {
        window
            .worktrees
            .iter()
            .all(|known| known.together.is_none())
    });
    bench
        .harness
        .wait_for_window("it is listed again", |window| {
            let order = places::attached(&window.worktrees, "app");
            order == [COLORS, NOTES, ROUTE, BLINKS]
        });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_that_is_ready_says_whose_way_its_merge_is_in() {
    let mut bench = Bench::new(Some("exit 0"));
    let blinks = Place::new("app", BLINKS);
    let says = |bench: &mut Bench, place: &Place, words: &str| {
        let words = words.to_owned();
        bench.harness.wait_for_window("the line says it", |window| {
            let (_, told) = window.told_of(place);
            told.is_some_and(|told| told == words)
        });
    };
    // An agent at work, on another file: in nobody's way.
    let session = bench
        .client
        .create_session(CreateSession {
            program: "cat".to_owned(),
            cwd: "/".to_owned(),
            env: vec![("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))],
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: "icon-menu".to_owned(),
                base: String::new(),
            }),
            ..CreateSession::default()
        })
        .expect("the session starts");
    let at_work = PathBuf::from(&session.cwd);
    let commit = |bench: &mut Bench, file: &str| {
        std::fs::write(at_work.join(file), "other words\n").expect("write a file");
        git(&at_work, &["add", file]);
        git(&at_work, &["commit", "--quiet", "--message", file]);
        bench
            .harness
            .act(|window, w, cx| window.list_worktrees(w, cx));
    };
    commit(&mut bench, "menu");
    let ready = "in nobody's way · the window is hidden from the menu of the icon";
    says(&mut bench, &blinks, ready);
    // The one that is ready with another conflicts with it, which the line
    // already says; the other is in its way.
    let colors = Place::new("app", COLORS);
    says(
        &mut bench,
        &colors,
        "in the way of route-requests · the eye and the color of its agent on each tab",
    );
    bench
        .harness
        .click_on(&format!("end:{}", place("app", BLINKS)));
    bench
        .harness
        .wait_for_window("it is asked", |window| window.can_agree());
    let before = bench
        .harness
        .act_for(|window| window.in_the_way_before_merging(&blinks, End::Ready));
    assert_eq!(
        before,
        " Its merge is in nobody's way, from what the others committed so far."
    );
    bench.in_both_themes("in_nobodys_way_asked");
    bench.harness.press("escape");

    // It commits on the file of the one that is ready.
    commit(&mut bench, "tray");
    let ready = "in the way of icon-menu · the window is hidden from the menu of the icon";
    says(&mut bench, &blinks, ready);
    bench.in_both_themes("in_the_way_listed");
    // The question of those that go together says it of each.
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| window.can_agree());
    bench.in_both_themes("in_the_way_together");
    bench.harness.press("escape");
    bench
        .harness
        .click_on(&format!("end:{}", place("app", BLINKS)));
    bench
        .harness
        .wait_for_window("it is asked", |window| window.can_agree());
    let before = bench
        .harness
        .act_for(|window| window.in_the_way_before_merging(&blinks, End::Ready));
    assert_eq!(
        before,
        " Its merge is in the way of icon-menu, from what it committed so far."
    );
    bench.in_both_themes("in_the_way_asked");
    // It is told, and prevents nothing.
    bench.harness.press("enter");
    bench.harness.wait_for_window("it is merged", |window| {
        !window.worktrees.iter().any(|known| known.name == BLINKS)
    });
    assert!(bench.app.join("tray").exists());
}

impl Bench {
    /// Asks something from a worktree, in a session that is left there.
    fn ask(&mut self, name: &str, title: &str) -> u64 {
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
        let ask = Ask {
            title: title.to_owned(),
            queries: vec![Query {
                choices: vec!["This one".to_owned(), "That one".to_owned()],
                ..Query::default()
            }],
            ..Ask::default()
        };
        let id = self.client.ask(&session.id, ask).expect("it is asked");
        self.harness.wait_for_window("it is known", |window| {
            let mut questions = window.known_questions().questions.iter();
            questions.any(|question| question.id == id)
        });
        id
    }

    fn put_away(&mut self, id: u64) {
        self.client
            .change_question(id, QuestionChange::PutAway)
            .expect("it is put away");
        self.harness.wait_for_window("it is over", |window| {
            let questions = &window.known_questions().questions;
            !questions
                .iter()
                .any(|known| known.id == id && known.is_open())
        });
    }

    fn is_drawn(&mut self, part: &str) -> bool {
        self.harness.draw();
        self.harness
            .act_for(|window| window.drawn.at(part).is_some())
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_waits_for_an_answer_goes_with_others_only_when_it_is_ticked() {
    let mut bench = Bench::empty(Some("exit 0"));
    bench.make("bones", "bones", "the bones are drawn");
    bench.make("tabs", "tabs", "the tabs have a color");
    bench.make("wheel", "wheel", "the wheel scrolls");
    bench.show_the_button();
    let first = bench.ask("wheel", "How fast does it scroll?");
    bench.harness.click_on(&place("app", ""));
    bench.harness.click_on("together:app");
    bench
        .harness
        .wait_for_window("it can be agreed to", |window| {
            window.said.is_some() && window.can_agree()
        });
    // It is shown, and not ticked.
    let rows = bench.picks().rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(bench.wanted(), ["bones", "tabs"]);
    assert!(!bench.is_drawn("without-answer"));
    bench.in_both_themes("together_waits_for_an_answer");

    // Ticked on purpose, what is passed over is said first.
    bench.harness.click_on("pick:wheel");
    assert_eq!(bench.wanted(), ["bones", "tabs", "wheel"]);
    assert!(bench.is_drawn("without-answer"));
    bench.in_both_themes("together_without_an_answer");

    // One that asks while this is shown is unticked, and ticked again once
    // nothing is asked; the other stays as the user left it.
    let second = bench.ask("tabs", "Which color?");
    assert_eq!(bench.wanted(), ["bones", "wheel"]);
    bench.put_away(second);
    assert_eq!(bench.wanted(), ["bones", "tabs", "wheel"]);

    bench
        .harness
        .wait_for_window("it can be agreed to", |window| {
            window.said.is_some() && window.can_agree()
        });
    bench.harness.press("enter");
    bench.harness.wait_for_window("they are merged", |window| {
        let mut left = window.worktrees.iter();
        !left.any(|known| ["bones", "tabs", "wheel"].contains(&known.name.as_str()))
    });
    assert!(bench.app.join("wheel").is_file());
    // It still waits, where the user finds it.
    let still = bench.harness.act_for(|window| {
        let mut questions = window.known_questions().questions.iter();
        questions.any(|question| question.id == first && question.is_open())
    });
    assert!(still);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_that_waits_for_an_answer_says_so_where_it_is_merged() {
    let mut bench = Bench::empty(None);
    bench.make("wheel", "wheel", "the wheel scrolls");
    let wheel = Place::new("app", "wheel");
    bench.harness.click_on(&place("app", "wheel"));
    bench.in_both_themes("ready_header");
    let id = bench.ask("wheel", "How fast does it scroll?");
    bench.harness.click_on(&place("app", "wheel"));
    let told = |bench: &mut Bench| bench.harness.act_for(|window| window.told_of(&wheel));
    assert_eq!(
        told(&mut bench),
        (
            Some(Mark::Waiting),
            Some("ready, but waits for your answer · How fast does it scroll?".to_owned())
        )
    );
    bench.in_both_themes("ready_but_waits");
    // The header leads to the question.
    bench.harness.click_on("state-of-shown");
    bench.harness.draw();
    let shown = |bench: &mut Bench| bench.harness.act_for(Workspace::question_shown);
    assert_eq!(shown(&mut bench), Some(id));

    // The merge says it first, and leads there too.
    let merge = format!("end:{}", place("app", "wheel"));
    bench.harness.click_on(&merge);
    bench.harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    assert!(bench.is_drawn("without-answer"));
    bench.in_both_themes("merge_without_an_answer");
    bench.harness.click_on("without-answer");
    assert!(bench.harness.act_for(|window| window.said.is_none()));
    assert_eq!(shown(&mut bench), Some(id));

    // Once nothing is asked, it is as it was.
    bench.put_away(id);
    let (mark, words) = told(&mut bench);
    assert_eq!(mark, Some(Mark::Done));
    assert_eq!(
        words.as_deref(),
        Some("in nobody's way · the wheel scrolls")
    );
    bench.harness.click_on(&merge);
    bench.harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    assert!(!bench.is_drawn("without-answer"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_merge_stops_for_what_is_asked_while_its_tests_run() {
    let check = "while [ ! -e $OUT/go ]; do sleep 0.01; done";
    let mut bench = Bench::empty(Some(check));
    bench.make("bones", "bones", "the bones are drawn");
    bench.make("tabs", "tabs", "the tabs have a color");
    bench.show_the_button();
    bench.merge();
    bench.wait_for("the tests run", |step| *step == TogetherStep::Testing);
    let id = bench.ask("tabs", "Which color?");
    bench.let_go();
    let why = "tabs asked you something meanwhile: Which color?";
    bench.wait_for("it stops", |step| {
        *step == TogetherStep::Passed(why.to_owned())
    });
    assert!(!bench.app.join("tabs").exists());
    bench.harness.click_on(&place("app", FOLDER));
    assert!(bench.is_drawn("without-answer"));
    bench.in_both_themes("together_asked_meanwhile");
    bench.harness.click_on("without-answer");
    let shown = bench.harness.act_for(Workspace::question_shown);
    assert_eq!(shown, Some(id));
    bench.harness.click_on(&place("app", FOLDER));
    bench.harness.click_on("next-step");
    bench.harness.wait_for_window("they are merged", |window| {
        !window.worktrees.iter().any(|known| known.name == "bones")
    });
    assert!(bench.app.join("tabs").is_file());
}
