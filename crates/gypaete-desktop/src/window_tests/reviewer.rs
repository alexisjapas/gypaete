//! The review of the work of a worktree by an agent that did not write it
//! (ADR 0058), as the window shows it: on the line of the worktree, and in
//! the question that merges it.

use gypaete_client::{
    Asked, Card, InWorktree, Outcome, Point, Review, ReviewStep, SessionInfo, Verdict,
};
use gypaete_term::GridSize;

use crate::review::Page;
use crate::status;
use crate::workspace::Face;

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
    let card = Card {
        for_you: "The wheel scrolls the terminal, three lines at a time.".to_owned(),
        could_go_wrong: "- Not tried with a touchpad.".to_owned(),
        ..Card::default()
    };
    client
        .mark_ready_with(
            &author.cwd,
            "the wheel scrolls",
            Some(author.id.clone()),
            Vec::new(),
            card,
        )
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
    // Its reviewer at work keeps "Merge" from the line (ADR 0064).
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
    let merge = format!("end:{}", place("app", "fix"));
    let mark = format!("{merge} being reviewed");
    assert!(is_drawn(&mut harness, &mark));
    assert!(!is_drawn(&mut harness, &merge));
    harness.picture("reviewer_at_work_light");
    // The mark shows the reviewer.
    harness.click_on(&mark);
    harness.wait_for_window("its reviewer is shown", |window| {
        window.selected() == Some(&reviewer)
    });
    // The menu merges without waiting, after the question.
    let actions = harness.act_for(|window| {
        let mut worktrees = window.worktrees.iter();
        let worktree = worktrees.find(|known| Place::of_worktree(known) == fix);
        let worktree = worktree.expect("listed").clone();
        window.actions_of_worktree(&worktree, &[])
    });
    assert!(actions.contains(&Action::MergeWithoutWaiting(fix.clone())));
    assert!(actions.contains(&Action::MergeOnceReviewed {
        place: fix.clone(),
        on: true,
    }));
    let without_waiting = Action::MergeWithoutWaiting(fix.clone());
    harness.act(|window, w, cx| window.choose(without_waiting, w, cx));
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    harness.draw();
    harness.picture("reviewer_at_work_asked_light");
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

/// The review in words that is shown, and which face of it.
fn words_of(harness: &mut Harness) -> (Option<Face>, Option<Page>) {
    harness
        .window
        .update(&mut harness.cx, |window, _, cx| {
            let view = window.review().map(|view| view.read(cx));
            let face = view.and_then(|view| view.face());
            (face, view.and_then(|view| view.words_page().cloned()))
        })
        .expect("window is open")
}

fn is_drawn(harness: &mut Harness, name: &str) -> bool {
    harness.draw();
    harness
        .window
        .update(&mut harness.cx, |window, _, _| window.drawn.at(name))
        .expect("window is open")
        .is_some()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_review_in_words_says_who_says_what_and_asks_its_author_for_a_fix() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    let claude = harness.connector.runtime_dir.path().join("claude");
    write_program(&claude, FAKE_CLAUDE);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
    harness.act(|window, w, cx| window.list_agents(w, cx));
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
    // Its repository has its review off: the author speaks alone.
    harness.act(|window, w, cx| window.set_review("app".to_owned(), false, w, cx));
    harness.wait_for_window("its review is off", |window| !window.is_reviewed("app"));
    let card = Card {
        for_you: "The wheel scrolls the terminal, three lines at a time. Also in the list. \
                  And in the changes. Never sideways."
            .to_owned(),
        could_go_wrong: "- Not tried with a touchpad.\n- Fast wheels may skip a line.".to_owned(),
        ..Card::default()
    };
    client
        .mark_ready_with(
            &author.cwd,
            "the wheel scrolls",
            Some(author.id.clone()),
            Vec::new(),
            card,
        )
        .expect("it is ready");
    let fix = Place::new("app", "fix");
    harness.wait_for_window("it is ready", |window| {
        window.end_of(&fix) == Some(End::Ready)
    });
    harness.click_on(&place("app", "fix"));
    // The button above its terminal is "Review", with a dot until it is seen.
    assert!(harness.act_for(|window| window.has_unseen_words(&fix)));
    assert!(is_drawn(&mut harness, "new-review"));
    harness.click_on("changes");
    harness.draw();
    let (face, page) = words_of(&mut harness);
    assert_eq!(face, Some(Face::Words));
    let page = page.expect("the page is drawn");
    assert_eq!(page.title, "The wheel scrolls");
    assert!(
        page.under.ends_with("1 commit · not reviewed"),
        "{}",
        page.under
    );
    let chips: Vec<_> = page
        .chips
        .iter()
        .map(|chip| chip.said.words.as_str())
        .collect();
    assert_eq!(chips[0], "Goes with main");
    assert_eq!(chips.last(), Some(&"Its author only"));
    assert!(
        page.state
            .as_ref()
            .is_some_and(|state| state.words.contains("the review is off in this repository"))
    );
    assert_eq!(page.for_you.len(), 1);
    assert!(page.for_you[0].words.ends_with("And in the changes."));
    assert_eq!(page.good_to_know.len(), 2);
    assert!(is_drawn(&mut harness, "words-ask"));
    assert!(!is_drawn(&mut harness, "new-review"));
    assert!(!harness.act_for(|window| window.has_unseen_words(&fix)));
    harness.picture("review_in_words_author_only_light");

    // The code is the other face.
    harness.click_on("the-code");
    assert_eq!(words_of(&mut harness).0, Some(Face::Code));
    assert!(is_drawn(&mut harness, "compared"));
    harness.click_on("in-words");
    assert_eq!(words_of(&mut harness).0, Some(Face::Words));

    // A review found something since: what to look at is gold.
    harness.act(|window, w, cx| window.set_review("app".to_owned(), true, w, cx));
    harness.wait_for_window("its review is on", |window| window.is_reviewed("app"));
    client
        .mark_ready_with(
            &author.cwd,
            "the wheel scrolls",
            Some(author.id.clone()),
            Vec::new(),
            Card::default(),
        )
        .expect("it is ready again");
    harness.wait_for_window("its reviewer reads it", |window| {
        window.sessions.iter().any(SessionInfo::is_reviewer)
    });
    let reviewer = harness.act_for(|window| {
        let reviewer = window.sessions.iter().find(|tab| tab.is_reviewer());
        reviewer.expect("it is listed").id.clone()
    });
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnStarted));
    let verdict = Verdict {
        outcome: Outcome::Blocking,
        does: "The wheel scrolls the terminal.".to_owned(),
        asked: Asked::Partly,
        missing: "the touchpad does not scroll".to_owned(),
        points: vec![
            Point {
                blocking: true,
                what: "Scrolling down moves the text down.".to_owned(),
                details: "The sign of the wheel is the other way.".to_owned(),
                ..Point::default()
            },
            Point {
                what: "Three lines is less than other terminals scroll.".to_owned(),
                ..Point::default()
            },
        ],
        ..Verdict::default()
    };
    client.reviewed(&reviewer, verdict).expect("it is taken");
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnEnded));
    // A turn of its author counts once the points were handed to it.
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
    harness.wait_for_window("its author is at rest", |window| {
        let mut sessions = window.sessions.iter();
        sessions.any(|tab| tab.id == author.id && tab.is_at_rest())
    });
    harness.draw();
    let page = words_of(&mut harness).1.expect("the page is drawn");
    assert!(
        page.under.ends_with("reviewed at the commit that is ready"),
        "{}",
        page.under
    );
    let last = page.chips.last().expect("its marks");
    assert_eq!(
        (last.said.words.as_str(), last.gold),
        ("2 points to look at", true)
    );
    assert_eq!(page.for_you[0].words, "The wheel scrolls the terminal.");
    // The card said before is kept.
    assert_eq!(page.good_to_know.len(), 3);
    let keys: Vec<String> = page
        .to_look_at
        .iter()
        .map(|point| point.key.clone())
        .collect();
    assert_eq!(keys[0], "asked");
    harness.picture("review_in_words_light");

    // What does not matter is folded, and kept so.
    harness.click_on("wave:asked");
    harness.draw();
    let page = words_of(&mut harness).1.expect("the page is drawn");
    assert_eq!(page.points(), 1);
    assert_eq!(harness.act_for(|window| window.waved_here(&fix)), ["asked"]);

    // A point goes to its author.
    let point = &keys[1];
    harness.click_on(&format!("fix:{point}"));
    harness.wait_for_window("it is sent", |window| {
        window
            .told_in_words()
            .is_some_and(|said| said.starts_with("Sent to"))
    });
    assert!(is_drawn(&mut harness, &format!("sent:{point}")));
    harness.draw();
    harness.picture("review_in_words_sent_light");

    // Merge does not wait for anything.
    harness.click_on("words-merge");
    harness.wait_for_window("it is asked", |window| {
        matches!(window.said, Some(Said::Ending { .. }))
    });
    // Its row says as the page: the point that was left went to its author.
    assert!(harness.act_for(|window| window.watch_of(&fix)) == Some("1 point sent".to_owned()));
    assert!(is_drawn(&mut harness, "watch:fix"));
    assert!(is_drawn(&mut harness, "changes:fix"));
    harness.draw();
    harness.picture("review_in_words_merge_light");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_review_in_words_shows_a_scene_that_changed_before_and_after() {
    use gypaete_client::PicturesStep;
    use image::{Rgba, RgbaImage};

    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 900.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    // Its window is drawn by copying three scenes; one of them gets a blue
    // band in the worktree, and another one a dot.
    let picture = |path: &std::path::Path, band: Option<(u32, u32, u32, u32)>| {
        let mut picture = RgbaImage::from_pixel(320, 200, Rgba([236, 232, 224, 255]));
        if let Some((left, top, right, bottom)) = band {
            for x in left..right {
                for y in top..bottom {
                    picture.put_pixel(x, y, Rgba([60, 90, 160, 255]));
                }
            }
        }
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("make it");
        picture.save(path).expect("save it");
    };
    write_program(
        &app.join(".gypaete/pictures"),
        "#!/bin/sh\ncp scenes/*.png \"$1\"/\n",
    );
    std::fs::write(app.join(".gypaete/pictures-from"), "scenes\n").expect("write a file");
    for scene in ["list", "merge", "menu"] {
        picture(&app.join(format!("scenes/{scene}.png")), None);
    }
    git(&app, &["add", "."]);
    git(&app, &["commit", "--quiet", "--message", "pictures"]);
    harness.act(|window, w, cx| window.set_review("app".to_owned(), false, w, cx));
    harness.wait_for_window("its review is off", |window| !window.is_reviewed("app"));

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
                branch: "blue".to_owned(),
                base: String::new(),
            }),
            ..CreateSession::default()
        })
        .expect("the agent starts");
    let path = std::path::PathBuf::from(&author.cwd);
    picture(&path.join("scenes/merge.png"), Some((200, 40, 260, 70)));
    picture(&path.join("scenes/menu.png"), Some((10, 150, 12, 152)));
    git(&path, &["add", "."]);
    git(&path, &["commit", "--quiet", "--message", "Blue"]);
    client
        .mark_ready_with(
            &author.cwd,
            "the merge is blue",
            Some(author.id.clone()),
            Vec::new(),
            Card::default(),
        )
        .expect("it is ready");
    harness.wait_for_window("its pictures are compared", |window| {
        let mut worktrees = window.worktrees.iter();
        let worktree = worktrees.find(|known| known.repository == "app" && known.name == "blue");
        let pictures = worktree.and_then(|known| known.readiness.as_ref()?.pictures.as_ref());
        pictures.is_some_and(|pictures| pictures.step == PicturesStep::Compared)
    });
    harness.click_on(&place("app", "blue"));
    harness.click_on("changes");
    let page = words_of(&mut harness).1.expect("the page is drawn");
    assert_eq!(page.pictures, "2 scenes change · 1 looks the same");
    let chips: Vec<&str> = page.chips.iter().map(|chip| &*chip.said.words).collect();
    assert!(chips.contains(&"2 scenes change"), "{chips:?}");
    let drawn = page.drawn.expect("they are shown");
    assert_eq!(drawn.changed[0].name, "menu");
    assert_eq!(
        (drawn.changed[1].x, drawn.changed[1].y),
        (200, 40),
        "the band of merge"
    );
    let read = |harness: &mut Harness| {
        harness.draw();
        harness
            .window
            .update(&mut harness.cx, |window, _, cx| {
                window.review().map(|view| view.read(cx).pictures_read())
            })
            .expect("window is open")
            .expect("the review is open")
    };
    let deadline = Instant::now() + TIMEOUT;
    while read(&mut harness).0 < 2 {
        assert!(Instant::now() < deadline, "the pictures are never read");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(is_drawn(&mut harness, "picture:before"));
    assert!(is_drawn(&mut harness, "picture:after"));
    // The other scene is behind "1 more".
    assert!(is_drawn(&mut harness, "pictures-more"));
    harness.click_on("pictures-more");
    harness.click_on("scene:merge");
    while read(&mut harness).0 < 4 {
        assert!(Instant::now() < deadline, "the pictures are never read");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(read(&mut harness).1.as_deref(), Some("merge"));
    harness.picture("review_in_words_pictures_light");
}

/// The review of the worktree `fix` of the repository `app`, as the window
/// knows it.
fn review_of(harness: &mut Harness) -> Option<Review> {
    harness.act_for(|window| {
        let mut worktrees = window.worktrees.iter();
        let fix = worktrees.find(|known| known.repository == "app" && known.name == "fix");
        fix.and_then(|known| known.readiness.as_ref())
            .and_then(|ready| ready.review.clone())
    })
}

/// What keeps "Merge" from the line also keeps the worktree out of those
/// merged together.
fn held_back(harness: &mut Harness) -> Option<&'static str> {
    let review = review_of(harness)?;
    let fix = Place::new("app", "fix");
    let at_work = harness.act_for(|window| window.review_at_work(&fix));
    crate::review::holds_back(&review, at_work)
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn merge_waits_for_a_reviewer_at_work_and_comes_back_whatever_ends_it() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1100., 640.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    // What is agreed to ahead goes through the check.
    write_program(&app.join(".gypaete/check"), "#!/bin/sh\nexit 0\n");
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
    harness.report(&author.id, AgentEvent::new(AgentEventKind::Started));
    let fix = Place::new("app", "fix");
    let merge = format!("end:{}", place("app", "fix"));
    let mark = format!("{merge} being reviewed");
    // Commits, says that it is ready, and returns its reviewer, at work.
    let ready = |harness: &mut Harness, text: &str| {
        std::fs::write(path.join("wheel"), text).expect("write a file");
        git(&path, &["add", "wheel"]);
        git(&path, &["commit", "--quiet", "--message", "Scroll"]);
        let before: Vec<_> = harness.act_for(|window| {
            let reviewers = window.sessions.iter().filter(|tab| tab.is_reviewer());
            reviewers.map(|tab| tab.id.clone()).collect()
        });
        client
            .mark_ready_with(
                &author.cwd,
                "the wheel scrolls",
                Some(author.id.clone()),
                Vec::new(),
                Card::default(),
            )
            .expect("it is ready");
        harness.wait_for_window("its reviewer reads it", |window| {
            window
                .sessions
                .iter()
                .any(|tab| tab.is_reviewer() && !before.contains(&tab.id))
        });
        let reviewer = harness.act_for(|window| {
            let mut reviewers = window.sessions.iter();
            let reviewer = reviewers.find(|tab| tab.is_reviewer() && !before.contains(&tab.id));
            reviewer.expect("it is listed").id.clone()
        });
        harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnStarted));
        harness.wait_for_window("it is at work", |window| window.review_at_work(&fix));
        reviewer
    };
    let reviewer = ready(&mut harness, "scrolls\n");
    assert!(is_drawn(&mut harness, &mark));
    assert_eq!(held_back(&mut harness), Some("its review is not over"));

    // Agreed to ahead, then taken back.
    let once = |on| Action::MergeOnceReviewed {
        place: Place::new("app", "fix"),
        on,
    };
    harness.act(|window, w, cx| window.choose(once(true), w, cx));
    harness.wait_for_window("it is agreed to", |window| {
        window.merges_once_reviewed(&fix)
    });
    let actions = harness.act_for(|window| {
        let mut worktrees = window.worktrees.iter();
        let worktree = worktrees.find(|known| Place::of_worktree(known) == fix);
        window.actions_of_worktree(worktree.expect("listed"), &[])
    });
    assert!(actions.contains(&once(false)), "{actions:?}");
    assert!(is_drawn(&mut harness, &mark));
    harness.picture("reviewer_merges_once_reviewed_light");
    harness.act(|window, w, cx| window.choose(once(false), w, cx));
    harness.wait_for_window("it is taken back", |window| {
        !window.merges_once_reviewed(&fix)
    });

    // A reviewer that waits for the user holds nothing back.
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::Blocked));
    harness.wait_for_window("it waits", |window| !window.review_at_work(&fix));
    assert!(is_drawn(&mut harness, &merge));
    assert!(!is_drawn(&mut harness, &mark));
    assert_eq!(held_back(&mut harness), None);
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::Unblocked));
    harness.wait_for_window("it is at work again", |window| window.review_at_work(&fix));
    assert!(is_drawn(&mut harness, &mark));

    // Void: it ended its turn without a verdict.
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it counts for nothing", |window| {
        !window.review_at_work(&fix)
    });
    let void = review_of(&mut harness).expect("it is reviewed");
    assert!(matches!(void.step, ReviewStep::Void(_)), "{void:?}");
    assert!(is_drawn(&mut harness, &merge));
    assert_eq!(held_back(&mut harness), None);

    // Over, with nothing that blocks.
    let reviewer = ready(&mut harness, "scrolls both ways\n");
    assert!(is_drawn(&mut harness, &mark));
    let verdict = Verdict {
        outcome: Outcome::Clear,
        does: "The wheel scrolls the terminal.".to_owned(),
        asked: Asked::Yes,
        ..Verdict::default()
    };
    client.reviewed(&reviewer, verdict).expect("it is taken");
    harness.report(&reviewer, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it is over", |window| {
        window.worktrees.iter().any(|known| {
            let review = known
                .readiness
                .as_ref()
                .and_then(|ready| ready.review.as_ref());
            review.is_some_and(|review| review.step == ReviewStep::Over)
        })
    });
    assert_eq!(
        line_of(&mut harness, "fix"),
        "reviewed · nothing blocks · the wheel scrolls"
    );
    assert!(is_drawn(&mut harness, &merge));
    assert!(!is_drawn(&mut harness, &mark));
    assert_eq!(held_back(&mut harness), None);
}
