//! The page of a project (ADR 0065): what a click on its name opens.

use super::gallery::{ALL, WIDE_AND_NARROW, client, path_of, show, turn};
use super::*;

/// A README as many are: HTML, pictures and badges around Markdown.
const README: &str = "\
<p align=\"center\"><img src=\"docs/window.png\" alt=\"The window\"></p>

# Gypaete

[![CI](https://ci.example/badge.svg)](https://ci.example)

A native cockpit for supervising **coding agents** that run in parallel, each \
in a git worktree of its own. See [the guide](docs/guide.md) and \
[its site](https://example.org).

## What it does

- One line for each worktree, with what its agent does
- The changes of a branch, read and commented before they are merged
- What waits for you, in one place

## Try it

```sh
nix develop
run-desktop
```

| Command | What it does |
|---------|--------------|
| `gypaete list` | The sessions |
| `gypaete project` | A repository at a glance |
";

/// Commits `count` times, so many days ago.
pub(super) fn commit_days_ago(directory: &std::path::Path, count: usize, days: u64, words: &str) {
    let now = std::time::SystemTime::now();
    let since = now
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is right");
    let date = format!("@{} +0000", since.as_secs() - days * 24 * 3600);
    for _ in 0..count {
        let made = std::process::Command::new("git")
            .arg("-C")
            .arg(directory)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(["commit", "--quiet", "--allow-empty", "--message", words])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .status()
            .expect("run git");
        assert!(made.success());
    }
}

/// A tab in a worktree of `app`, which is made for it, whose agent is called
/// `title`.
pub(super) fn agent_in(harness: &mut Harness, branch: &str, title: &str) -> SessionId {
    agent_of(harness, "app", branch, title)
}

/// The same, of any repository.
pub(super) fn agent_of(
    harness: &mut Harness,
    repository: &str,
    branch: &str,
    title: &str,
) -> SessionId {
    let says = format!(r"printf '\033]0;{title}\007> hi\r\n'");
    agent_that(harness, repository, branch, title, &says)
}

/// The same, with a program that does this before it repeats what it is sent.
pub(super) fn agent_that(
    harness: &mut Harness,
    repository: &str,
    branch: &str,
    title: &str,
    does: &str,
) -> SessionId {
    // The name of the program is what tells which agent it is.
    harness.install_program("claude", does);
    let program = harness.connector.runtime_dir.path().join("agents/claude");
    let program = program.to_string_lossy().into_owned();
    let create = CreateSession {
        worktree: Some(InWorktree {
            repository: repository.to_owned(),
            branch: branch.to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&[program])
    };
    let session = client(harness)
        .create_session(create)
        .expect("a session is started");
    let (id, wanted) = (session.id.clone(), title.to_owned());
    harness.wait_for_window("it is listed under its worktree", move |window| {
        let tab = window.sessions.iter().find(|tab| tab.id == id);
        tab.is_some_and(|tab| tab.title == wanted)
            && window
                .worktrees
                .iter()
                .any(|known| Some(Place::of_worktree(known)) == tab.map(Place::of))
    });
    let started = AgentEvent::new(AgentEventKind::Started).model("claude-opus-5-5");
    harness.report(&session.id, started);
    session.id
}

pub(super) fn open_the_page(harness: &mut Harness, project: &str) {
    harness.click_on(&format!("name:{project}"));
    let wanted = project.to_owned();
    harness.wait_for_window("the page has what git tells", move |window| {
        window.project_shown() == Some(&wanted) && window.project_told().is_some()
    });
}

/// Waits until it is written that the page was shown.
fn wait_until_kept(harness: &mut Harness) {
    let deadline = Instant::now() + TIMEOUT;
    while !harness.cx.update(|cx| left::kept(cx)).project {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
}

pub(super) fn is_drawn(harness: &mut Harness, part: &str) -> bool {
    harness.draw();
    let part = part.to_owned();
    harness.act_for(move |window| window.drawn.at(&part).is_some())
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_click_on_the_name_of_a_project_opens_its_page() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let app = add_a_repository(&mut harness, "app");
    let agent = agent_in(&mut harness, "fix", "Fix it");
    let fix = Place::new("app", "fix");
    harness.click_on(&place("app", "fix"));
    harness.wait_for_window("the worktree is shown", |window| {
        window.place == Place::new("app", "fix")
    });

    // Its page, and not one of its agents. The list says which it is.
    open_the_page(&mut harness, "app");
    assert!(is_drawn(&mut harness, "project-page"));
    assert!(harness.act_for(|window| window.place == Place::new("app", "")));
    assert!(!is_drawn(&mut harness, "project-waiting"));
    let told = harness.act_for(|window| window.project_told().cloned());
    let told = told.expect("it was told");
    assert_eq!((told.commits, told.branches.len()), (1, 2));

    // Something waits: it is said there, and leads to its agent.
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::Blocked, "Bash")),
    );
    harness.wait_for_window("the agent waits", |window| {
        window
            .sessions
            .iter()
            .any(|tab| tab.status == Status::Waiting)
    });
    assert!(is_drawn(&mut harness, "project-waiting"));
    harness.click_on(&format!("waits:{agent}"));
    let shown = agent.clone();
    harness.wait_for_window("the agent is shown", move |window| {
        window.selected() == Some(&shown) && window.project_shown().is_none()
    });
    assert!(!is_drawn(&mut harness, "project-page"));

    // Escape goes back to where one was, and so does the key that closes a
    // tab, which closes none.
    for key in ["escape", "ctrl-shift-w"] {
        open_the_page(&mut harness, "app");
        harness.press(key);
        let back = fix.clone();
        harness.wait_for_window("the worktree is shown again", move |window| {
            window.place == back && window.project_shown().is_none()
        });
        assert!(harness.act_for(|window| window.said.is_none()));
    }

    // The settings go over it, and it is there again after them.
    open_the_page(&mut harness, "app");
    harness.click_on("settings");
    harness.wait_for_window("the settings are shown", |window| {
        window.in_settings && window.project_shown().is_none()
    });
    harness.press("escape");
    harness.wait_for_window("the page is there again", |window| {
        window.project_shown() == Some("app")
    });

    // What is committed there is told once its agent stops working.
    git(&app, &["branch", "later"]);
    commit_days_ago(&app, 1, 0, "one more");
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::TurnEnded, "Done.")),
    );
    harness.wait_for_window("the commit is told", |window| {
        window
            .project_told()
            .is_some_and(|told| told.commits == 2 && told.branches.len() == 3)
    });

    // Its worktrees and its agents are clicked on.
    harness.click_on(&format!("project-agent:{agent}"));
    harness.wait_for_window("the agent is shown", move |window| {
        window.selected() == Some(&agent) && window.project_shown().is_none()
    });
    open_the_page(&mut harness, "app");
    harness.click_on(&format!("project-{}", place("app", "fix")));
    harness.wait_for_window("the worktree is shown", move |window| {
        window.place == fix && window.project_shown().is_none()
    });

    // From the list folded to its marks as well. A line of the list leaves it.
    harness.click_on("eye");
    harness.wait_for_window("the list is folded", |window| window.panel.folded);
    harness.click_on("repository:app");
    harness.wait_for_window("the page is shown", |window| {
        window.project_shown() == Some("app")
    });
    harness.click_on(&place("app", ""));
    harness.wait_for_window("the working tree is shown", |window| {
        window.place == Place::new("app", "") && window.project_shown().is_none()
    });

    // With a daemon that does not know of projects, what the window knows is
    // there all the same.
    harness.click_on("eye");
    harness.wait_for_window("the list is unfolded", |window| !window.panel.folded);
    open_the_page(&mut harness, "app");
    harness.act(|window, _, cx| {
        window.project_of_an_older_daemon();
        cx.notify();
    });
    harness.draw();
    assert!(harness.act_for(|window| window.project_has_trouble()));
    let line = format!("project-{}", place("app", "fix"));
    assert!(is_drawn(&mut harness, &line));
    show(&mut harness, "project-older-daemon", WIDE_AND_NARROW);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_next_window_opens_on_the_page_that_was_shown() {
    let mut harness = Harness::start("printf one; cat");
    let kept = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(kept, cx));
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(&mut harness, "app");
    open_the_page(&mut harness, "app");
    wait_until_kept(&mut harness);
    harness.reopen_window();
    harness.wait_for_window("the page is shown", |window| {
        window.project_shown() == Some("app") && window.project_told().is_some()
    });

    // One that is not known any more has none.
    client(&harness)
        .remove_repository("app")
        .expect("it is forgotten");
    harness.reopen_window();
    harness.wait_for_window("a terminal is shown", |window| {
        window.project_shown().is_none() && window.selected().is_some()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_page_of_a_project() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    harness.resize(1160., 720.);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "~"
    });
    harness.install_agent("claude");
    let app = add_a_repository(&mut harness, "app");
    // One where nothing was done but its first commit.
    open_the_page(&mut harness, "app");
    show(&mut harness, "project-new", WIDE_AND_NARROW);

    std::fs::remove_file(app.join("README")).expect("remove it");
    std::fs::write(app.join("README.md"), README).expect("write it");
    git(&app, &["add", "--all"]);
    for (index, count) in [2, 0, 5, 1, 0, 0, 3, 8, 4, 0, 1, 6, 0, 2, 9, 3, 0, 0, 4, 2]
        .into_iter()
        .enumerate()
    {
        let days = 62 - 3 * index as u64;
        commit_days_ago(&app, count, days, "Draw what falls out of the list");
    }
    for (branch, days, words) in [
        (
            "two-computers",
            6,
            "Ask the other computer for its worktrees",
        ),
        ("pipe-wrench", 19, "Try a daemon that restarts by itself"),
    ] {
        git(&app, &["checkout", "--quiet", "-b", branch]);
        commit_days_ago(&app, 2, days, words);
        git(&app, &["checkout", "--quiet", "main"]);
    }
    for merged in ["falling-bones", "tray-icon", "small-capitals"] {
        git(&app, &["branch", merged]);
    }

    // One from before the last commit of the main branch, the others from it.
    let tabs = agent_in(&mut harness, "fix-tabs", "Fix the tabs");
    commit_days_ago(&app, 1, 0, "Name what is missing");
    let scroll = agent_in(&mut harness, "scroll-wheel", "Scroll with the wheel");
    let notes = agent_in(&mut harness, "release-notes", "Write the release notes");
    let ready = path_of(&mut harness, &Place::new("app", "scroll-wheel"));
    commit_days_ago(&ready, 3, 0, "Scroll by the line");
    let there = path_of(&mut harness, &Place::new("app", "fix-tabs"));
    commit_days_ago(&there, 1, 0, "Keep the tabs where they are");
    client(&harness)
        .mark_ready(&ready.to_string_lossy(), "the wheel scrolls", None)
        .expect("it is ready");
    turn(
        &mut harness,
        &scroll,
        Some((AgentEventKind::TurnEnded, "It scrolls.")),
    );
    turn(&mut harness, &tabs, None);
    turn(
        &mut harness,
        &notes,
        Some((
            AgentEventKind::Blocked,
            "Bash: Run the tests of the whole workspace",
        )),
    );
    harness.wait_for_window("each says its state", |window| {
        window.end_of(&Place::new("app", "scroll-wheel")) == Some(End::Ready)
            && window
                .sessions
                .iter()
                .any(|tab| tab.status == Status::Waiting)
            && window
                .sessions
                .iter()
                .any(|tab| tab.status == Status::Working)
    });
    harness.click_on(TERMINALS);
    open_the_page(&mut harness, "app");
    harness.wait_for_window("its README is read", |window| {
        window
            .project_told()
            .is_some_and(|told| told.branches.len() == 9)
    });
    show(&mut harness, "project", ALL);
    // As high as it is, for all of it to be seen.
    for (name, width) in [("whole", 1160.), ("whole-narrow", 600.)] {
        harness.resize(width, 1500.);
        for theme in ["light", "dark"] {
            harness.wait_for_marble();
            harness.draw();
            harness.picture(&format!("project-{name}-{theme}"));
            harness.act(|window, _, cx| window.switch_theme(cx));
        }
    }
    harness.resize(1160., 720.);
    harness.click_on("eye");
    show(&mut harness, "project-folded-list", WIDE_AND_NARROW);
}
