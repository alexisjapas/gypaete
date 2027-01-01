//! The page of all projects (ADR 0065): what waits for the user in any of
//! them, and a line for each. The projects are made up.

use std::path::{Path, PathBuf};

use gypaete_client::{Ask, Query};

use super::gallery::{ALL, WIDE, WIDE_AND_NARROW, client, path_of, show, turn};
use super::project::{agent_of, commit_days_ago, is_drawn};
use super::topics::write_topic;
use super::*;

/// A project: its name, what its README says, how much was committed how
/// many days ago, and its topics, with their stage and what they need.
pub(super) struct Made {
    pub(super) name: &'static str,
    pub(super) readme: &'static str,
    pub(super) commits: &'static [(u64, usize)],
    pub(super) topics: &'static [(&'static str, &'static str, &'static str, &'static str)],
}

pub(super) const HARBOR: Made = Made {
    name: "harbor",
    readme: "# Harbor\n\nWho is moored where, for a small marina. It runs on one computer.\n",
    commits: &[(9, 2), (8, 5), (7, 9), (6, 12), (5, 3), (1, 2), (0, 4)],
    topics: &[
        ("berths", "Berths on a map", "shipped", ""),
        ("tides", "Tides of the week", "shipped", ""),
        ("night", "Lights at night", "trial", ""),
        ("bookings", "Bookings", "development", ""),
        ("payments", "Payments by the night", "development", ""),
        ("letters", "Letters to the owners", "idea", ""),
        ("winter", "Winter storage", "idea", "payments"),
        ("season", "A summary of the season", "idea", "winter"),
        ("old-paper", "The paper register", "dropped", ""),
    ],
};

pub(super) const LANTERN: Made = Made {
    name: "lantern",
    readme: "# Lantern\n\nA quiet game about a lighthouse, played with one hand\n",
    commits: &[(12, 1), (4, 2), (1, 3)],
    topics: &[
        ("fog", "Fog that moves", "trial", ""),
        ("boats", "Boats that answer", "design", ""),
        ("music", "Music for the storm", "idea", "boats"),
    ],
};

pub(super) const QUARRY: Made = Made {
    name: "quarry",
    readme: "# Quarry\n\nStones and their densities.\n",
    commits: &[(75, 3), (60, 1)],
    topics: &[
        ("table", "The table of stones", "shipped", ""),
        ("units", "Other units", "idea", ""),
    ],
};

/// A repository with what it is made of, that the daemon knows.
pub(super) fn make(harness: &mut Harness, made: &Made) -> PathBuf {
    let top = harness.connector.runtime_dir.path().join(made.name);
    std::fs::create_dir_all(&top).expect("create the repository");
    git(&top, &["init", "--quiet", "--initial-branch", "main"]);
    for (days, count) in made.commits {
        commit_days_ago(&top, *count, *days, "Work on it");
    }
    if !made.readme.is_empty() {
        std::fs::write(top.join("README.md"), made.readme).expect("write a file");
    }
    for (name, title, stage, needs) in made.topics {
        let mut text = format!("# {title}\n\n- Stage: {stage}\n");
        if !needs.is_empty() {
            text.push_str(&format!("- Needs: {needs}\n"));
        }
        write_topic(&top, name, &text);
    }
    if !made.readme.is_empty() || !made.topics.is_empty() {
        amend_with_all(&top);
    }
    add(harness, &top, made.name);
    top
}

/// Puts what is in the folder in the last commit, which keeps its date.
pub(super) fn amend_with_all(top: &Path) {
    git(top, &["add", "--all"]);
    let date = std::process::Command::new("git")
        .arg("-C")
        .arg(top)
        .args(["log", "-1", "--format=%cI"])
        .output()
        .expect("run git");
    let date = String::from_utf8_lossy(&date.stdout).trim().to_owned();
    let amended = std::process::Command::new("git")
        .arg("-C")
        .arg(top)
        .args(["-c", "user.name=Test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["commit", "--quiet", "--amend", "--no-edit"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_COMMITTER_DATE", date)
        .status()
        .expect("run git");
    assert!(amended.success());
}

fn add(harness: &mut Harness, top: &Path, name: &str) {
    client(harness)
        .add_repository(&top.to_string_lossy(), name)
        .expect("the repository is added");
    let wanted = name.to_owned();
    harness.wait_for_window("the repository is listed", move |window| {
        let mut worktrees = window.worktrees.iter();
        worktrees.any(|worktree| worktree.repository == wanted)
    });
}

pub(super) fn start(harness: &mut Harness) {
    harness.resize(1160., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
}

pub(super) fn wait_until_read(harness: &mut Harness, count: usize) {
    harness.wait_for_window("the projects are read", move |window| {
        window.home_told().len() == count && window.home_reads() == (0, 0)
    });
    harness.draw();
}

pub(super) fn ask(harness: &mut Harness, tab: &SessionId, title: &str) -> u64 {
    let ask = Ask {
        title: title.to_owned(),
        context: "There are two.".to_owned(),
        queries: vec![Query {
            text: "Which one?".to_owned(),
            why: "They differ.".to_owned(),
            choices: vec!["One".to_owned(), "Two".to_owned()],
            recommended: Some(0),
        }],
        document: None,
        replaces: None,
    };
    let id = client(harness).ask(tab, ask).expect("it is asked");
    harness.wait_for_window("the question is known", move |window| {
        let mut questions = window.known_questions().questions.iter();
        questions.any(|question| question.id == id)
    });
    id
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn all_projects_are_on_a_page_of_their_own() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    // Nothing leads to it where there is no project.
    assert!(!is_drawn(&mut harness, "all-projects"));
    make(&mut harness, &HARBOR);
    let quarry = make(&mut harness, &QUARRY);
    harness.install_agent("claude");
    let berths = agent_of(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &berths, None);

    harness.click_on("all-projects");
    harness.wait_for_window("the page is shown", |window| {
        window.home_shown() && window.in_page() && window.project_shown().is_none()
    });
    wait_until_read(&mut harness, 2);
    for part in [
        "home-line:harbor",
        "home-topics:harbor",
        "home-activity:quarry",
        "home-add",
    ] {
        assert!(is_drawn(&mut harness, part), "{part}");
    }
    assert!(!is_drawn(&mut harness, "home-waits"), "nothing waits");

    // A click on an agent goes to its terminal.
    harness.click_on(&format!("home-agent:{berths}"));
    let wanted = berths.clone();
    harness.wait_for_window("its terminal is shown", move |window| {
        window.selected() == Some(&wanted) && !window.in_page()
    });

    // A click on a project opens its page, which goes back to this one, and
    // this one to the terminal.
    harness.press("ctrl-shift-h");
    harness.wait_for_window("the page is back", |window| window.home_shown());
    harness.click_on("home-line:quarry");
    harness.wait_for_window("the page of the project is shown", |window| {
        window.project_shown() == Some("quarry") && !window.home_open()
    });
    harness.press("escape");
    harness.wait_for_window("all of them are shown", |window| window.home_shown());
    harness.press("escape");
    let wanted = berths.clone();
    harness.wait_for_window("the terminal is shown", move |window| {
        window.selected() == Some(&wanted) && !window.in_page()
    });

    // Over the page of a project, it goes back to that one.
    harness.click_on("name:quarry");
    harness.wait_for_window("the page of the project is shown", |window| {
        window.project_shown() == Some("quarry")
    });
    harness.click_on("all-projects");
    harness.wait_for_window("all of them are shown", |window| {
        window.home_shown() && window.project_shown().is_none()
    });
    harness.press("escape");
    harness.wait_for_window("the page of the project is shown", |window| {
        window.project_shown() == Some("quarry")
    });

    // The settings go over it, and it stays when a project goes away.
    harness.press("ctrl-shift-h");
    harness.act(|window, w, cx| window.open_settings(w, cx));
    harness.wait_for_window("the settings are shown", |window| {
        window.in_settings && !window.home_shown()
    });
    harness.press("escape");
    harness.wait_for_window("all of them are shown", |window| window.home_shown());
    client(&harness)
        .remove_repository("quarry")
        .expect("it is forgotten");
    harness.wait_for_window("its line is gone", |window| {
        window.home_told() == ["harbor"] && window.home_shown()
    });
    assert!(!is_drawn(&mut harness, "home-line:quarry"));

    // Added again, it is read without being asked for.
    add(&mut harness, &quarry, "quarry");
    wait_until_read(&mut harness, 2);
    assert!(is_drawn(&mut harness, "home-line:quarry"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_waits_in_any_project_is_a_click_away() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make(&mut harness, &HARBOR);
    make(&mut harness, &LANTERN);
    harness.install_agent("claude");
    let asks = agent_of(&mut harness, "harbor", "bookings", "Book a berth");
    let blocked = agent_of(&mut harness, "lantern", "boats", "Boats that answer");
    let ready = agent_of(&mut harness, "lantern", "fog", "Fog that moves");
    turn(&mut harness, &asks, None);
    let secret = "Bash: a command that is only said where it is answered";
    turn(
        &mut harness,
        &blocked,
        Some((AgentEventKind::Blocked, secret)),
    );
    let place = Place::new("lantern", "fog");
    let path = path_of(&mut harness, &place);
    commit_days_ago(&path, 1, 0, "Move the fog");
    client(&harness)
        .mark_ready(&path.to_string_lossy(), "the fog moves", None)
        .expect("it is ready");
    turn(
        &mut harness,
        &ready,
        Some((AgentEventKind::TurnEnded, "It moves.")),
    );
    let question = ask(&mut harness, &asks, "Which map for the berths?");
    harness.press("ctrl-shift-h");
    wait_until_read(&mut harness, 2);
    let cards = [
        format!("waits:question:{question}"),
        format!("waits:{blocked}"),
        "waits:lantern/fog".to_owned(),
    ];
    for card in &cards {
        assert!(is_drawn(&mut harness, card), "{card}");
    }
    show(&mut harness, "home-waits", WIDE_AND_NARROW);

    harness.click_on(&cards[0]);
    let wanted = asks.clone();
    harness.wait_for_window("the question is beside its agent", move |window| {
        window.selected() == Some(&wanted) && window.question_shown() == Some(question)
    });
    harness.press("ctrl-shift-h");
    harness.wait_for_window("the page is back", |window| window.home_shown());

    // The keyboard goes through the same things.
    harness.press("down");
    harness.press("right");
    harness.press("enter");
    let wanted = place.clone();
    harness.wait_for_window("what is ready is shown", move |window| {
        window.place == wanted && !window.in_page()
    });
    harness.press("ctrl-shift-h");
    harness.press("down");
    harness.press("right");
    harness.press("down");
    harness.press("enter");
    let wanted = blocked.clone();
    harness.wait_for_window("the agent that cannot go on is shown", move |window| {
        window.selected() == Some(&wanted) && !window.in_page()
    });
    harness.press("ctrl-shift-h");
    harness.press("down down down down down");
    harness.press("enter");
    harness.wait_for_window("the second project is shown", |window| {
        window.project_shown() == Some("lantern")
    });
    // Back there, the keyboard is where it was.
    harness.press("escape");
    harness.press("up");
    harness.press("enter");
    harness.wait_for_window("the first project is shown", |window| {
        window.project_shown() == Some("harbor")
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn only_what_changed_is_read_again() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let harbor = make(&mut harness, &HARBOR);
    make(&mut harness, &LANTERN);
    make(&mut harness, &QUARRY);
    harness.press("ctrl-shift-h");
    // No more than two at a time, whatever there is to read.
    let (busy, later) = harness.act_for(|window| window.home_reads());
    assert!(busy <= 2 && busy + later <= 3, "{busy} and {later}");
    wait_until_read(&mut harness, 3);

    // Another one is made to look as if nothing was told of it: it stays
    // so, and only the one that changed is read.
    harness.act(|window, _, _| window.home_has_trouble("quarry", None));
    harness.act(|window, _, _| window.home_has_trouble("harbor", None));
    git(
        &harbor,
        &["worktree", "add", "--quiet", "-b", "side", "../side"],
    );
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("the one that changed is read", |window| {
        window.home_told() == ["harbor", "lantern"] && window.home_reads() == (0, 0)
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_next_window_opens_on_all_projects_when_they_were_shown() {
    let mut harness = Harness::start("printf one; cat");
    let kept = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(kept, cx));
    start(&mut harness);
    make(&mut harness, &QUARRY);
    // A window that was never on it does not open on it.
    harness.reopen_window();
    harness.wait_for_window("a terminal is shown", |window| {
        !window.home_open() && window.selected().is_some()
    });

    harness.press("ctrl-shift-h");
    let deadline = Instant::now() + TIMEOUT;
    while !harness.cx.update(|cx| left::kept(cx)).home {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
    harness.reopen_window();
    harness.wait_for_window("the page is shown", |window| {
        window.home_shown() && window.home_told() == ["quarry"]
    });
    harness.press("escape");
    harness.wait_for_window("what was under it is shown", |window| {
        !window.in_page() && window.selected().is_some()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_page_of_all_projects() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make(&mut harness, &HARBOR);
    make(&mut harness, &LANTERN);
    make(&mut harness, &QUARRY);
    // Nothing is said of it, and nothing is planned.
    let plain = Made {
        name: "pebble",
        readme: "",
        commits: &[(3, 1)],
        topics: &[],
    };
    make(&mut harness, &plain);
    // Nothing was ever committed.
    let new = Made {
        name: "willow",
        readme: "",
        commits: &[],
        topics: &[],
    };
    make(&mut harness, &new);
    let gone = Made {
        name: "timber",
        readme: "# Timber\n\nBeams.\n",
        commits: &[(2, 1)],
        topics: &[],
    };
    let gone = make(&mut harness, &gone);
    std::fs::rename(&gone, gone.with_file_name("elsewhere")).expect("it is moved");
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("it is missing", |window| {
        window.is_missing(&Place::new("timber", ""))
    });
    harness.install_agent("claude");
    let berths = agent_of(&mut harness, "harbor", "bookings", "Book a berth");
    let other = agent_of(&mut harness, "harbor", "tidy", "Tidy the settings");
    let boats = agent_of(&mut harness, "lantern", "boats", "Boats that answer");
    turn(&mut harness, &berths, None);
    turn(&mut harness, &other, None);
    turn(
        &mut harness,
        &boats,
        Some((AgentEventKind::Blocked, "Bash: play the game")),
    );
    ask(&mut harness, &berths, "Which map for the berths?");
    harness.press("ctrl-shift-h");
    wait_until_read(&mut harness, 5);
    show(&mut harness, "home", ALL);

    // The one the keyboard is on.
    harness.press("down");
    harness.press("down");
    show(&mut harness, "home-keyboard", WIDE);
    harness.press("down");
    for _ in 0..8 {
        harness.press("down");
    }
    show(&mut harness, "home-end", WIDE_AND_NARROW);

    harness.click_on("eye");
    harness.wait_for_window("the list is folded", |window| window.panel.folded);
    assert!(is_drawn(&mut harness, "all-projects"));
    show(&mut harness, "home-list-folded", WIDE);
    harness.click_on("eye");
    harness.wait_for_window("the list is unfolded", |window| !window.panel.folded);

    harness.act(|window, _, cx| {
        window.home_has_trouble("lantern", Some("the object 16e6af1 is not there"));
        window.home_has_trouble("quarry", None);
        window.home_has_trouble("pebble", None);
        cx.notify();
    });
    // Back to its top, where what is said of all of them is.
    for _ in 0..9 {
        harness.press("up");
    }
    assert!(is_drawn(&mut harness, "home-too-old"));
    show(&mut harness, "home-trouble", WIDE_AND_NARROW);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn fifteen_projects_are_read_two_at_a_time() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let names = [
        "harbor", "lantern", "quarry", "meadow", "compass", "pebble", "orchard", "signal",
        "timber", "willow", "cinder", "marble", "ferry", "thicket", "beacon",
    ];
    for (at, name) in names.into_iter().enumerate() {
        let of = [&HARBOR, &LANTERN, &QUARRY][at % 3];
        make(
            &mut harness,
            &Made {
                name,
                readme: of.readme,
                commits: &of.commits[of.commits.len() - 2..],
                topics: of.topics,
            },
        );
    }
    harness.install_agent("claude");
    for (at, name) in ["harbor", "signal", "beacon"].into_iter().enumerate() {
        let tab = agent_of(&mut harness, name, "side", "Tidy the settings");
        turn(&mut harness, &tab, None);
        if at == 1 {
            ask(&mut harness, &tab, "What to keep of the old settings?");
        }
    }
    // Eight more that are ready: not all of them have a card.
    for name in &names[..8] {
        let main = path_of(&mut harness, &Place::new(name, ""));
        let path = main.with_file_name(format!("{name}-done"));
        git(
            &main,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "done",
                &path.to_string_lossy(),
            ],
        );
        commit_days_ago(&path, 1, 0, "Do it");
        client(&harness)
            .mark_ready(&path.to_string_lossy(), "it is done", None)
            .expect("it is ready");
    }
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    let began = Instant::now();
    harness.press("ctrl-shift-h");
    let mut most = 0;
    // The names are there before anything is read.
    assert!(is_drawn(&mut harness, "home-line:harbor"));
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let (reads, told) =
            harness.act_for(|window| (window.home_reads(), window.home_told().len()));
        most = most.max(reads.0);
        if told == names.len() && reads == (0, 0) {
            break;
        }
        assert!(Instant::now() < deadline, "{told} are read, {reads:?}");
        harness.draw();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(most <= 2, "{most} at a time");
    println!(
        "fifteen projects read in {} ms",
        began.elapsed().as_millis()
    );
    assert!(is_drawn(&mut harness, "waits:more-to-merge"));
    show(&mut harness, "home-fifteen", ALL);
    harness.click_on("waits:more-to-merge");
    assert!(!is_drawn(&mut harness, "waits:more-to-merge"));
    // From its end, back to its top.
    for _ in 0..40 {
        harness.press("down");
    }
    harness.wait_for_window("the end is seen", |window| {
        window.drawn.at("home-line:beacon").is_some()
    });
    show(&mut harness, "home-fifteen-end", WIDE);
}
