//! Repositories folded to their name in the list when nothing is active in
//! them, and unfolded by the sign before it.

use super::gallery::{WIDE, client, show, turn};
use super::*;

fn is_folded(harness: &mut Harness, repository: &str) -> bool {
    let repository = repository.to_owned();
    harness.act_for(move |window| window.is_folded(&repository))
}

fn is_drawn(harness: &mut Harness, part: &str) -> bool {
    harness.draw();
    let part = part.to_owned();
    harness.act_for(move |window| window.drawn.at(&part).is_some())
}

fn wait_until_folded(harness: &mut Harness, repository: &str, folded: bool) {
    let repository = repository.to_owned();
    harness.wait_for_window("it is folded or unfolded", move |window| {
        window.is_folded(&repository) == folded
    });
}

/// A repository the daemon knows, but that this window did not add.
fn known_repository(harness: &mut Harness, name: &str) -> std::path::PathBuf {
    let directory = harness.connector.runtime_dir.path().join(name);
    std::fs::create_dir_all(&directory).expect("create the repository");
    git(&directory, &["init", "--quiet", "--initial-branch", "main"]);
    git(
        &directory,
        &["commit", "--quiet", "--allow-empty", "--message", "first"],
    );
    let path = directory.to_string_lossy().into_owned();
    client(harness)
        .add_repository(&path, "")
        .expect("the repository is added");
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    let wanted = name.to_owned();
    harness.wait_for_window("the repository is listed", move |window| {
        let mut worktrees = window.worktrees.iter();
        worktrees.any(|worktree| worktree.repository == wanted)
    });
    directory
}

/// Moves the pointer to the terminal, away from the list.
fn away_from_the_list(harness: &mut Harness) {
    harness.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(800.), px(300.)),
        pressed_button: None,
        modifiers: Modifiers::default(),
    }));
    harness.draw();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_repository_where_nothing_is_active_is_folded_to_its_name() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1000., 600.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });

    // One the user adds is open: it is what they want to see.
    let app = add_a_repository(&mut harness, "app");
    add_a_worktree(&mut harness, &app, "fix");
    assert!(!is_folded(&mut harness, "app"));
    assert!(is_drawn(&mut harness, &place("app", "fix")));

    // One where nothing is active is folded: only its name is left, with
    // how many lines it hides, and what is done from it.
    let quiet = known_repository(&mut harness, "quiet");
    wait_until_folded(&mut harness, "quiet", true);
    assert!(!is_drawn(&mut harness, &place("quiet", "")));
    assert!(is_drawn(&mut harness, "folded:quiet"));
    assert!(is_drawn(&mut harness, "new-worktree:quiet"));
    harness.click_on("new-worktree:quiet");
    harness.wait_for_window("a name is asked", |window| window.naming.is_some());
    harness.press("escape");
    harness.wait_for_window("nothing is asked", |window| window.naming.is_none());
    assert!(is_folded(&mut harness, "quiet"), "its button folds nothing");

    // A click on the sign before its name unfolds it, and another one folds
    // it again. A right click opens its menu, and folds nothing.
    harness.click_on("fold:quiet");
    wait_until_folded(&mut harness, "quiet", false);
    assert!(is_drawn(&mut harness, &place("quiet", "")));
    assert!(!is_drawn(&mut harness, "folded:quiet"));
    harness.right_click_on("repository:quiet");
    harness.wait_for_window("its menu is open", |window| window.menu.is_some());
    harness.press("escape");
    assert!(!is_folded(&mut harness, "quiet"));
    harness.click_on("fold:quiet");
    wait_until_folded(&mut harness, "quiet", true);

    // What it says at its end unfolds it too. Its name opens its page, which
    // is one of its places: it is unfolded then.
    harness.click_on("folded:quiet");
    wait_until_folded(&mut harness, "quiet", false);
    harness.click_on("fold:quiet");
    wait_until_folded(&mut harness, "quiet", true);
    harness.click_on("name:quiet");
    harness.wait_for_window("its page is shown", |window| {
        window.project_shown() == Some("quiet")
    });
    assert!(!is_folded(&mut harness, "quiet"));
    harness.press("escape");
    harness.wait_for_window("its page is closed", |window| {
        window.project_shown().is_none()
    });
    away_from_the_list(&mut harness);
    wait_until_folded(&mut harness, "quiet", true);

    // Dragged to another place, a repository is not folded for that.
    let from = harness.middle_of_part("repository:app");
    let to = harness.middle_of_part("repository:quiet");
    harness.hold(from, to);
    harness.release_button_at(to);
    harness.draw();
    assert!(!is_folded(&mut harness, "app"));

    // It unfolds when something starts there, and stays folded if the user
    // folds it then, but says that an agent works there.
    let create = CreateSession {
        cwd: quiet.to_string_lossy().into_owned(),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let session = client(&harness)
        .create_session(create)
        .expect("a session is started");
    wait_until_folded(&mut harness, "quiet", false);
    turn(&mut harness, &session.id, None);
    harness.click_on("fold:quiet");
    wait_until_folded(&mut harness, "quiet", true);
    show(&mut harness, "folded-repository", WIDE);

    // Unfolded by hand, it folds again once nothing is active there.
    harness.click_on("fold:quiet");
    wait_until_folded(&mut harness, "quiet", false);
    client(&harness)
        .close_session(&session.id)
        .expect("the session is closed");
    wait_until_folded(&mut harness, "quiet", true);

    // What leads to one of its places unfolds it. Once it is left, it folds
    // again, but not while the pointer is over the list: no line moves from
    // under it.
    harness.act(|window, w, cx| window.select_place(Place::new("quiet", ""), w, cx));
    wait_until_folded(&mut harness, "quiet", false);
    harness.click_on(&place("", ""));
    harness.wait_for_window("the place is left", |window| window.place.is_loose());
    assert!(!is_folded(&mut harness, "quiet"));
    away_from_the_list(&mut harness);
    wait_until_folded(&mut harness, "quiet", true);
}
