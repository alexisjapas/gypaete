//! A tour of the window: every screen and every state it has, each drawn in
//! both themes, in a wide window, a narrow one and a low one. It is what to
//! look at when the look of the window changes: what is on one page is not
//! seen to differ from what is on another until they are side by side.
//!
//! The pictures go where `GYPAETE_SCREENSHOT_DIR` says, under the name of the
//! state, the size and the theme. Without it only the states are gone
//! through.

use super::*;
use crate::task_prompt::WorktreePrompt;

/// The seed of the marble of every picture.
const STONE: u32 = 7;

/// The sizes a state is drawn at.
#[derive(Clone, Copy)]
pub(super) enum Size {
    Wide,
    Narrow,
    /// Less high than what the window keeps all of its parts for.
    Low,
}

pub(super) const WIDE: &[Size] = &[Size::Wide];
pub(super) const WIDE_AND_NARROW: &[Size] = &[Size::Wide, Size::Narrow];
pub(super) const ALL: &[Size] = &[Size::Wide, Size::Narrow, Size::Low];

impl Size {
    fn name(self) -> &'static str {
        match self {
            Self::Wide => "wide",
            Self::Narrow => "narrow",
            Self::Low => "low",
        }
    }

    fn of(self) -> (f32, f32) {
        match self {
            Self::Wide => (1160., 720.),
            Self::Narrow => (600., 640.),
            Self::Low => (900., 320.),
        }
    }
}

/// Draws the window as it is, at each size and in each theme, and leaves it
/// wide and light.
pub(super) fn show(harness: &mut Harness, name: &str, sizes: &[Size]) {
    // The same stone each time: two tours can be compared to the pixel.
    harness.act(|window, _, _| window.leave_nothing_to_chance(STONE, 0));
    if std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_none() {
        harness.draw();
        return;
    }
    for size in sizes {
        let (width, height) = size.of();
        harness.resize(width, height);
        for theme in ["light", "dark"] {
            harness.wait_for_marble();
            // The programs were told of the theme, and draw again.
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(15));
                harness.draw();
            }
            harness.picture(&format!("{name}-{}-{theme}", size.name()));
            harness.act(|window, _, cx| window.switch_theme(cx));
        }
    }
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
}

/// Rests the pointer on a part of the window for long enough that what it
/// says is shown, and draws it. A theme or a size that changes takes the
/// pointer away: each picture is made on its own.
fn show_under_the_pointer(harness: &mut Harness, name: &str, part: &str) {
    harness.act(|window, _, _| window.leave_nothing_to_chance(STONE, 0));
    for theme in ["light", "dark"] {
        harness.wait_for_marble();
        move_to(harness, NOTHING);
        let at = harness.middle_of_part(part);
        // It comes from beside it, as a hand does.
        move_to(harness, at - point(px(3.), px(0.)));
        move_to(harness, at);
        harness.cx.advance_clock(Duration::from_millis(700));
        harness.draw();
        harness.draw();
        harness.picture(&format!("{name}-wide-{theme}"));
        harness.act(|window, _, cx| window.switch_theme(cx));
    }
    move_to(harness, NOTHING);
}

fn move_to(harness: &mut Harness, position: Point<Pixels>) {
    harness.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers: Modifiers::default(),
    }));
    harness.draw();
}

/// What a program that stands for an agent prints: enough for a terminal to
/// look like one.
fn script(title: &str, lines: &str) -> [String; 3] {
    let script = format!("printf '\\033]0;{title}\\007{lines}\\r\\n'; cat");
    ["sh".to_owned(), "-c".to_owned(), script]
}

/// Opens a tab in a worktree of a repository, on a branch, which is made if
/// it is not there; without a branch, in the main working tree.
fn tab_in(
    harness: &mut Harness,
    repository: &str,
    branch: &str,
    title: &str,
    lines: &str,
) -> SessionId {
    let before = harness.act_for(|window| window.sessions.len());
    let (repository, branch) = (repository.to_owned(), branch.to_owned());
    let program = script(title, lines);
    harness.act(|window, w, cx| {
        let main = window
            .worktrees
            .iter()
            .find(|known| known.repository == repository && known.name.is_empty())
            .expect("the repository is listed");
        let create = CreateSession {
            cwd: main.path.clone(),
            worktree: (!branch.is_empty()).then(|| InWorktree {
                repository: repository.clone(),
                branch: branch.clone(),
                base: String::new(),
            }),
            ..session_to_create(&program)
        };
        window.start(create, None, w, cx);
    });
    let wanted = title.to_owned();
    harness.wait_for_window("the tab is there", move |window| {
        window.sessions.len() == before + 1
            && window.selected().is_some_and(|shown| {
                let tab = window.sessions.iter().find(|tab| tab.id == *shown);
                tab.is_some_and(|tab| tab.title == wanted)
            })
    });
    harness.act_for(|window| window.selected().cloned().expect("a tab is shown"))
}

pub(super) fn path_of(harness: &mut Harness, place: &Place) -> std::path::PathBuf {
    harness.act_for(|window| {
        window
            .worktrees
            .iter()
            .find(|known| Place::of_worktree(known) == *place)
            .map(|known| known.path.clone().into())
            .expect("the worktree is listed")
    })
}

fn commit(directory: &std::path::Path) {
    let words = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    git(directory, &words);
}

pub(super) fn client(harness: &Harness) -> Client {
    let socket = harness.connector.runtime_dir.daemon_socket();
    Client::connect(&socket, "test", |_| {}).expect("connect to the daemon")
}

pub(super) fn turn(harness: &mut Harness, tab: &SessionId, ends: Option<(AgentEventKind, &str)>) {
    harness.report(tab, AgentEvent::new(AgentEventKind::TurnStarted));
    if let Some((kind, detail)) = ends {
        harness.report(tab, AgentEvent::new(kind).detail(detail));
    }
}

fn open_menu(harness: &mut Harness, part: &str) {
    harness.right_click_on(part);
    harness.wait_for_window("a menu is open", |window| window.menu.is_some());
}

/// Closes a menu, a question or a prompt.
fn escape(harness: &mut Harness) {
    harness.press("escape");
    harness.wait_for_window("nothing is asked", |window| {
        window.menu.is_none()
            && window.said.is_none()
            && window.prompt.is_none()
            && window.naming.is_none()
            && window.renaming.is_none()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_list_and_of_what_is_asked() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "~"
    });

    // A task without a repository.
    harness.press("ctrl-shift-n");
    harness.wait_for_window("no repository is known", |window| window.prompt.is_some());
    show(&mut harness, "ask-task-no-repository", WIDE);
    escape(&mut harness);

    harness.install_agent("claude");
    harness.install_agent("codex");
    add_a_repository(&mut harness, "gypaete");
    add_a_repository(&mut harness, "website");

    // One place for each state its line can tell.
    // The signs are those of Claude Code, which no tab shows.
    let agent = "✳ Claude Code";
    let scroll = tab_in(&mut harness, "gypaete", "scroll-wheel", agent, "> done");
    let tabs = tab_in(
        &mut harness,
        "gypaete",
        "fix-tabs",
        "◐ Fix the tabs",
        "> ...",
    );
    let beside = tab_in(&mut harness, "gypaete", "fix-tabs", "cargo test", "ok");
    let notes = tab_in(&mut harness, "gypaete", "release-notes", agent, "> ?");
    let idea = tab_in(&mut harness, "gypaete", "old-idea", agent, "> done");
    let gone = tab_in(&mut harness, "gypaete", "by-hand", agent, "> done");
    let main = tab_in(&mut harness, "website", "", agent, "> hello");
    let app = path_of(&mut harness, &Place::new("gypaete", ""));
    add_a_worktree(&mut harness, &app, "empty-one");

    let ready = path_of(&mut harness, &Place::new("gypaete", "scroll-wheel"));
    commit(&ready);
    client(&harness)
        .mark_ready(&ready.to_string_lossy(), "the wheel scrolls", None)
        .expect("it is ready");
    let ended = AgentEventKind::TurnEnded;
    turn(&mut harness, &scroll, Some((ended, "It scrolls.")));
    turn(&mut harness, &tabs, None);
    turn(
        &mut harness,
        &notes,
        Some((
            AgentEventKind::Blocked,
            "Bash: Run the tests of the whole workspace, then the linter",
        )),
    );
    turn(&mut harness, &idea, Some((ended, "Nothing left to do.")));
    let removed = path_of(&mut harness, &Place::new("gypaete", "by-hand"));
    turn(&mut harness, &gone, None);
    git(
        &app,
        &["worktree", "remove", "--force", &removed.to_string_lossy()],
    );
    turn(&mut harness, &gone, Some((ended, "Removed.")));
    turn(&mut harness, &main, Some((ended, "All tests pass.")));
    let there = Place::new("gypaete", "by-hand");
    harness.wait_for_window("each says its state", |window| {
        window.end_of(&there) == Some(End::Removed)
            && window
                .worktrees
                .iter()
                .any(|known| known.readiness.is_some())
    });

    // Under a list that has less and less room, the settings are the first
    // to lose their word; what adds a repository keeps as much of its own as
    // there is room for.
    let mut under = |asked: f32| {
        harness.act(|window, w, cx| {
            window.panel.drag(px(asked), w.viewport_size().width);
            cx.notify();
        });
        harness.draw();
        show(&mut harness, &format!("list-of-{asked}"), WIDE);
        let settings = harness.part("settings");
        let add = harness.part("add-repository");
        assert!(add.right() <= settings.left(), "{add:?} {settings:?}");
        assert!(settings.right() < px(asked), "{settings:?}");
        (add.size.width, settings.size.width)
    };
    let (whole, word) = under(300.);
    let (still_whole, sign) = under(220.);
    let (cut, still_sign) = under(181.);
    assert!(sign < word && still_sign == sign, "{word:?} {sign:?}");
    assert!(still_whole == whole && cut < whole, "{whole:?} {cut:?}");
    under(292.);

    // The place that is shown has several tabs.
    let fix = place("gypaete", "fix-tabs");
    harness.click_on(&fix);
    harness.click_on(&format!("tab:{tabs}"));
    show(&mut harness, "list", ALL);
    // Showing another tab moves none of them, and a tab is reached at the
    // very top of the window.
    let other = harness.part(&format!("tab:{beside}"));
    assert_eq!(other.top(), px(0.));
    harness.click_on(&format!("tab:{beside}"));
    harness.draw();
    assert_eq!(harness.part(&format!("tab:{beside}")), other);
    turn(&mut harness, &tabs, Some((AgentEventKind::Blocked, "Bash")));
    let waits = tabs.clone();
    harness.wait_for_window("the tab beside waits", move |window| {
        let tab = window.sessions.iter().find(|tab| tab.id == waits);
        tab.is_some_and(|tab| tab.status == Status::Waiting)
    });
    show(&mut harness, "tab-beside-waiting", WIDE);
    turn(&mut harness, &tabs, None);
    harness.click_on(&format!("tab:{tabs}"));
    harness.click_on("eye");
    show(&mut harness, "list-folded", ALL);
    show_under_the_pointer(&mut harness, "tip-folded-place", &fix);
    show_under_the_pointer(&mut harness, "tip-folded-add", "add-repository");
    harness.click_on("eye");

    // What the pointer rests on.
    let scroll_line = place("gypaete", "scroll-wheel");
    for (name, part) in [
        ("hover-line", scroll_line.as_str()),
        ("hover-review", &format!("end:{scroll_line}")),
        ("hover-plus", "new-worktree:gypaete"),
        ("hover-new-tab", "new-tab"),
        ("hover-add", "add-repository"),
        ("hover-settings", "settings"),
        ("hover-tab", &format!("tab:{beside}")),
        ("hover-waiting", "waiting"),
    ] {
        show_under_the_pointer(&mut harness, name, part);
    }

    // The menus.
    for (name, part) in [
        ("menu-repository", "repository:gypaete"),
        ("menu-worktree", scroll_line.as_str()),
        ("menu-tab", &format!("tab:{beside}")),
    ] {
        open_menu(&mut harness, part);
        show(&mut harness, name, WIDE_AND_NARROW);
        escape(&mut harness);
    }
    harness.click_on("new-tab");
    harness.wait_for_window("a menu is open", |window| window.menu.is_some());
    show(&mut harness, "menu-new-tab", WIDE);
    escape(&mut harness);

    // The questions.
    harness.click_on(&place("gypaete", "release-notes"));
    show(&mut harness, "tab-waiting", WIDE);
    harness.act(|window, w, cx| window.choose(Action::CloseSession(notes.clone()), w, cx));
    show(&mut harness, "ask-close", ALL);
    escape(&mut harness);
    let remove = |worktree: &str| Action::RemoveWorktree {
        repository: "gypaete".to_owned(),
        worktree: worktree.to_owned(),
    };
    let told = |window: &Workspace| {
        matches!(
            &window.said,
            Some(Said::Removal {
                compared: Compared::Told(_),
                ..
            })
        )
    };
    let several = remove("fix-tabs");
    harness.act(|window, w, cx| window.choose(several, w, cx));
    harness.wait_for_window("the removal is asked", told);
    show(&mut harness, "ask-remove-running", ALL);
    harness.press("space");
    show(&mut harness, "ask-remove-ticked", WIDE);
    escape(&mut harness);
    let empty = remove("empty-one");
    harness.act(|window, w, cx| window.choose(empty, w, cx));
    harness.wait_for_window("the removal is asked", told);
    show(&mut harness, "ask-remove-empty", WIDE);
    escape(&mut harness);
    let forget = Action::ForgetRepository {
        repository: "website".to_owned(),
    };
    harness.act(|window, w, cx| window.choose(forget, w, cx));
    show(&mut harness, "ask-forget", WIDE);
    escape(&mut harness);

    // The end of a worktree: it is asked at once, with what its agent said
    // and what leads to its changes and its last words (ADR 0055).
    let button = format!("end:{scroll_line}");
    let fix_wheel = Place::new("gypaete", "scroll-wheel");
    harness.click_on(&button);
    harness.wait_for_window("the merge is asked", |window| window.said.is_some());
    show(&mut harness, "ask-merge-unread", ALL);
    harness.click_on("changes:scroll-wheel");
    harness.wait_for_window("its changes were opened", |window| {
        window.review().is_some() && window.said.is_none()
    });
    show(&mut harness, "worktree-changes", WIDE_AND_NARROW);
    // They were next to its changes.
    harness.click_on("close-side");
    harness.wait_for_window("its last words are read", |window| {
        window.place == fix_wheel && window.to_read(&fix_wheel).is_none()
    });
    show(&mut harness, "worktree-ready", WIDE_AND_NARROW);
    show_under_the_pointer(&mut harness, "hover-merge", "end-of-shown");
    show_under_the_pointer(&mut harness, "hover-merge-selected", &button);
    harness.click_on(&button);
    harness.wait_for_window("the merge is asked", |window| window.said.is_some());
    show(&mut harness, "ask-merge", ALL);
    escape(&mut harness);
    harness.click_on(&place("gypaete", "by-hand"));
    show(&mut harness, "worktree-removed", WIDE);
    show_under_the_pointer(&mut harness, "hover-bin", "end-of-shown");
    let bin = format!("end:{}", place("gypaete", "by-hand"));
    show_under_the_pointer(&mut harness, "hover-bin-selected", &bin);
    harness.click_on("end-of-shown");
    harness.wait_for_window("closing its tabs is asked", |window| window.said.is_some());
    show(&mut harness, "ask-end-removed", WIDE);
    escape(&mut harness);

    // What is refused.
    harness.act(|window, w, cx| {
        window.add_repository(std::env::temp_dir(), w, cx);
    });
    harness.wait_for_window("a refusal is said", |window| window.said.is_some());
    show(&mut harness, "refusal", WIDE_AND_NARROW);
    escape(&mut harness);

    // What is typed.
    harness.click_on("new-worktree:gypaete");
    harness.wait_for_window("a name is asked", |window| window.naming.is_some());
    // The daemon proposes a name by the clock: the tour has the same each time.
    harness.act(|window, _, _| {
        let naming = window.naming.take().expect("a name is asked");
        window.naming = Some(WorktreePrompt::new(naming.repository, naming.runs, "larch"));
    });
    show(&mut harness, "ask-name", ALL);
    harness.press("backspace");
    show(&mut harness, "ask-name-empty", WIDE);
    harness.press("f i x - t a b s");
    show(&mut harness, "ask-name-taken", WIDE);
    escape(&mut harness);
    let rename = Action::RenameBranch {
        repository: "gypaete".to_owned(),
        worktree: "fix-tabs".to_owned(),
        branch: "fix-tabs".to_owned(),
    };
    harness.act(|window, w, cx| window.choose(rename, w, cx));
    show(&mut harness, "ask-rename", WIDE);
    escape(&mut harness);
    harness.press("ctrl-shift-n");
    harness.wait_for_window("a task is asked for", |window| window.prompt.is_some());
    show(&mut harness, "ask-task", WIDE_AND_NARROW);
    harness.press("f i x space '");
    show(&mut harness, "ask-task-unfinished", WIDE);
    escape(&mut harness);

    // The places with nothing in them.
    harness.click_on(&place("gypaete", ""));
    show(&mut harness, "empty-repository", ALL);
    harness.click_on(&place("gypaete", "empty-one"));
    show(&mut harness, "empty-worktree", WIDE);

    // What is proposed.
    let proposal = Proposal {
        name: "falling-bones".to_owned(),
        agent: "claude".to_owned(),
        summary: "Animate the bones of what is merged".to_owned(),
        message: "The user wants an animation when a worktree is merged.\n\nPropose drawings \
                  first, then wait for an answer.\nIt has to be possible to turn it off, in the \
                  settings of the window, and it is not to move when nothing happens."
            .to_owned(),
        model: "opus".to_owned(),
        effort: "high".to_owned(),
        ..Proposal::default()
    };
    client(&harness)
        .propose(&beside, proposal)
        .expect("it is proposed");
    harness.click_on(&fix);
    harness.wait_for_window("it is proposed", |window| {
        window.sessions.iter().any(|tab| !tab.proposals.is_empty())
    });
    // Its tab says it, until its terminal is shown, where it is.
    show(&mut harness, "proposal-on-its-tab", WIDE);
    harness.click_on(&format!("tab:{beside}"));
    show(&mut harness, "proposal", ALL);
    harness.click_on("message-of-proposal");
    show(&mut harness, "proposal-whole", WIDE);
    harness.click_on("message-of-proposal");
    harness.click_on("change-proposal");
    show(&mut harness, "proposal-choice", ALL);
    harness.click_on("choose-Agent:Codex");
    show(&mut harness, "proposal-codex", WIDE);
    escape(&mut harness);
    harness.click_on(&format!("tab:{tabs}"));
    harness.click_on(TERMINALS);
    show(&mut harness, "proposal-elsewhere", WIDE);
    show_under_the_pointer(&mut harness, "hover-plus-selected", "new-terminal");

    // Several tabs on the screen, one of them held over another.
    harness.click_on(&fix);
    harness.drag_tab(&beside, "shown", (0.95, 0.5));
    harness.wait_for_window("two tabs share the screen", |window| {
        window.panes().len() == 2
    });
    show(&mut harness, "shared", WIDE_AND_NARROW);
    open_menu(&mut harness, &format!("tab:{beside}"));
    show(&mut harness, "menu-tab-shared", WIDE);
    escape(&mut harness);
    let from = harness.middle_of_part(&format!("tab:{beside}"));
    let onto = harness.part(&format!("pane:{tabs}"));
    let to = point(onto.center().x, onto.bottom() - px(20.));
    harness.hold(from, to);
    harness.picture("shared-dropping-wide-light");
    harness.drag_to(from);
    harness.release_button_at(from);

    // The settings, with agents and without.
    harness.click_on("settings");
    harness.wait_for_window("the settings are shown", |window| window.in_settings);
    show(&mut harness, "settings", ALL);
    show_under_the_pointer(&mut harness, "hover-setting", "frame:1");
    show_under_the_pointer(&mut harness, "hover-prefer", "prefer:codex");
    harness.act(|window, _, cx| {
        window.agents.clear();
        cx.notify();
    });
    show(&mut harness, "settings-no-agent", WIDE);
    harness.act(|window, _, cx| {
        window.agents_unknown = Some("version 2 of the choice is not known".to_owned());
        cx.notify();
    });
    show(&mut harness, "settings-unknown", WIDE);
    harness.press("escape");
    harness.leave_the_frame_to_the_window();
    show(&mut harness, "own-frame", WIDE_AND_NARROW);
    // The window can be closed whatever its width.
    let (narrow, height) = Size::Narrow.of();
    harness.resize(narrow, height);
    harness.draw();
    let close = harness.part("close-window");
    assert!(close.right() <= px(narrow), "{close:?}");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    show_under_the_pointer(&mut harness, "tip-close-window", "close-window");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_what_is_gone_stopped_or_out_of_reach() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "~"
    });
    let app = add_a_repository(&mut harness, "gypaete");
    let fix = tab_in(&mut harness, "gypaete", "fix-tabs", "◐ Claude Code", "> hi");
    let beside = tab_in(&mut harness, "gypaete", "fix-tabs", "cargo test", "ok");

    // One that is merged: its work is in the main working tree.
    let there = Place::new("gypaete", "fix-tabs");
    let path = path_of(&mut harness, &there);
    commit(&path);
    client(&harness)
        .mark_ready(&path.to_string_lossy(), "the tabs are dragged", None)
        .expect("it is ready");
    git(&app, &["merge", "--quiet", "fix-tabs"]);
    harness.act(|window, w, cx| window.list_worktrees(w, cx));
    harness.wait_for_window("it is merged", |window| {
        window.end_of(&there) == Some(End::Merged)
    });
    show(&mut harness, "worktree-merged", WIDE);
    harness.click_on("end-of-shown");
    harness.wait_for_window("its end is asked", |window| window.said.is_some());
    show(&mut harness, "ask-end-merged", WIDE);
    escape(&mut harness);

    // A program that cannot be started, in the place of its terminal.
    harness.act(|window, w, cx| {
        let create = session_to_create(&["/nowhere/claude".to_owned()]);
        window.start(create, None, w, cx);
    });
    let deadline = Instant::now() + TIMEOUT;
    loop {
        harness.draw();
        let view = harness.view();
        let failed = harness.cx.update(|cx| view.read(cx).failure().is_some());
        if failed {
            break;
        }
        assert!(Instant::now() < deadline, "the failure was never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
    show(&mut harness, "start-failed", WIDE);
    harness.press("ctrl-shift-w");

    // Directories that are gone.
    let gone = add_a_worktree(&mut harness, &app, "by-hand");
    std::fs::remove_dir_all(&gone).expect("remove it by hand");
    harness.click_on(&place("gypaete", "by-hand"));
    harness.wait_for_window("it is gone", |window| window.is_missing(&window.place));
    show(&mut harness, "worktree-gone", WIDE_AND_NARROW);
    let other = add_a_repository(&mut harness, "website");
    std::fs::rename(&other, other.with_file_name("moved")).expect("move the repository");
    harness.click_on(&place("website", ""));
    harness.wait_for_window("it is missing", |window| {
        window.place == Place::new("website", "") && window.is_missing(&window.place)
    });
    show(&mut harness, "repository-moved", WIDE_AND_NARROW);
    open_menu(&mut harness, "repository:website");
    show(&mut harness, "menu-repository-moved", WIDE);
    escape(&mut harness);

    // Nothing runs any more.
    harness.stop_everything();
    harness.start_daemon();
    harness.reopen_window();
    harness.resize(width, height);
    harness.wait_for_window("the tabs are listed, stopped", |window| {
        window.sessions.len() == 3 && window.sessions.iter().all(|tab| tab.stopped)
    });
    harness.click_on(&place("gypaete", "fix-tabs"));
    show(&mut harness, "stopped", ALL);
    harness.act(|window, w, cx| window.choose(Action::CloseSession(fix.clone()), w, cx));
    show(&mut harness, "ask-close-stopped", WIDE);
    escape(&mut harness);
    harness.drag_tab(&fix, "shown", (0.05, 0.5));
    harness.wait_for_window("two tabs share the screen", |window| {
        window.panes().len() == 2
    });
    show(&mut harness, "stopped-shared", WIDE_AND_NARROW);
    harness.act(|window, w, cx| window.put_apart(beside.clone(), w, cx));

    // The daemon.
    for (name, daemon) in [
        ("daemon-other", DaemonBuild::Other),
        ("daemon-successor", DaemonBuild::Successor),
    ] {
        harness.act(|window, _, cx| {
            window.daemon = daemon;
            cx.notify();
        });
        show(&mut harness, name, WIDE_AND_NARROW);
    }
    harness.click_on("eye");
    show(&mut harness, "daemon-folded", WIDE);
    harness.click_on("eye");
    harness.stop_daemon();
    harness.wait_for_window("the daemon is out of reach", |window| {
        window.disconnected().is_some()
    });
    show(&mut harness, "disconnected", WIDE_AND_NARROW);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_tabs_of_agents() {
    let mut harness = Harness::start(r"printf '\033]0;cargo test\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "cargo test"
    });

    // Programs that stand for the agents, each under the name of one: it is
    // what tells the window which color a tab has.
    let directory = harness.connector.runtime_dir.path().join("agents");
    let mut tabs = Vec::new();
    for (name, title) in [
        ("claude", "✳ Review the parser"),
        ("claude", "◐ Fix the tabs"),
        ("claude", "✳ Release notes"),
        ("codex", "Port the daemon"),
        ("opencode", "OpenCode"),
        ("vibe", "Mistral Vibe"),
    ] {
        harness.install_program(name, &format!("printf '\\033]0;{title}\\007'"));
        let program = directory.join(name).to_string_lossy().into_owned();
        harness.act(|window, w, cx| {
            window.start(session_to_create(&[program]), None, w, cx);
        });
        let count = tabs.len() + 2;
        harness.wait_for_window("the tab is there", |window| {
            window.sessions.len() == count
                && window.selected().is_some_and(|shown| {
                    let tab = window.sessions.iter().find(|tab| tab.id == *shown);
                    tab.is_some_and(|tab| tab.title == title)
                })
        });
        tabs.push(harness.act_for(|window| window.selected().cloned().expect("a tab is shown")));
    }
    let ended = Some((AgentEventKind::TurnEnded, "It is read."));
    turn(&mut harness, &tabs[0], ended);
    turn(&mut harness, &tabs[1], None);
    let asks = Some((AgentEventKind::Blocked, "Bash"));
    turn(&mut harness, &tabs[2], asks);
    turn(&mut harness, &tabs[3], None);
    let waits = tabs[2].clone();
    harness.wait_for_window("one waits", move |window| {
        let tab = window.sessions.iter().find(|tab| tab.id == waits);
        tab.is_some_and(|tab| tab.status == Status::Waiting)
    });
    // The tab that is shown says which model its agent runs.
    let active = AgentEvent::new(AgentEventKind::Active).model("claude-opus-5-6");
    harness.report(&tabs[1], active);
    let told = tabs[1].clone();
    harness.wait_for_window("the model is told", move |window| {
        let tab = window.sessions.iter().find(|tab| tab.id == told);
        tab.is_some_and(|tab| tab.model == "claude-opus-5-6")
    });
    harness.click_on(&format!("tab:{}", tabs[1]));
    let shown = harness.part(&format!("tab:{}", tabs[1]));
    let model = harness.part("model-of-shown");
    assert!(
        shown.left() < model.left() && model.right() <= shown.right(),
        "{model:?} {shown:?}"
    );
    show(&mut harness, "tabs-of-agents", ALL);
    harness.click_on(&format!("tab:{}", tabs[5]));
    show(&mut harness, "tabs-of-agents-vibe", WIDE);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_two_agents_in_one_folder() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "~"
    });
    let app = add_a_repository(&mut harness, "gypaete");
    tab_in(&mut harness, "gypaete", "scroll-wheel", "cargo test", "ok");

    let directory = harness.connector.runtime_dir.path().join("agents");
    let mut tabs = Vec::new();
    for title in ["◐ Review the parser", "✳ Fix the tabs"] {
        let lines = "\\r\\n  > Look at the tabs: the last one is cut.\\r\\n\\r\\n  Reading crates/gypaete-desktop/src/workspace/look.rs\\r\\n";
        harness.install_program("claude", &format!("printf '\\033]0;{title}\\007{lines}'"));
        let program = directory.join("claude").to_string_lossy().into_owned();
        let cwd = app.to_string_lossy().into_owned();
        harness.act(|window, w, cx| {
            let create = CreateSession {
                cwd,
                ..session_to_create(&[program])
            };
            window.start(create, None, w, cx);
        });
        harness.wait_for_window("the tab is there", |window| {
            window.selected().is_some_and(|shown| {
                let tab = window.sessions.iter().find(|tab| tab.id == *shown);
                tab.is_some_and(|tab| tab.title == title)
            })
        });
        tabs.push(harness.act_for(|window| window.selected().cloned().expect("a tab is shown")));
        turn(&mut harness, &tabs[tabs.len() - 1], None);
    }
    show(&mut harness, "two-agents", ALL);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_what_is_used_of_the_subscription() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    harness.wait_for_window("the terminal has its title", |window| {
        window.sessions.len() == 1 && window.sessions[0].title == "~"
    });
    harness.install_program("claude", r"printf '\033]0;✳ Fix the tabs\007'");
    let directory = harness.connector.runtime_dir.path().join("agents");
    let program = directory.join("claude").to_string_lossy().into_owned();
    harness.act(|window, w, cx| window.start(session_to_create(&[program]), None, w, cx));
    harness.wait_for_window("the agent is there", |window| window.sessions.len() == 2);
    let session = harness.act_for(|window| window.selected().cloned().expect("a tab is shown"));
    // Nothing is known yet: there is no bar.
    harness.draw();
    assert!(harness.act_for(|window| window.drawn.at("usage-claude").is_none()));

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
    let said = gypaete_client::Usage {
        agent: "claude".to_owned(),
        limits: vec![
            gypaete_client::UsageLimit {
                minutes: gypaete_client::UsageLimit::FIVE_HOURS,
                used_percent: 22.,
                resets_at: now + 2 * 3600 + 600,
            },
            gypaete_client::UsageLimit {
                minutes: gypaete_client::UsageLimit::WEEK,
                used_percent: 64.,
                resets_at: now + 5 * 24 * 3600 + 600,
            },
        ],
        mark: "1".to_owned(),
        told_at: 0,
    };
    gypaete_client::report_usage(
        &harness.connector.runtime_dir.daemon_socket(),
        "window test",
        &session,
        said,
        Duration::from_secs(5),
    )
    .expect("the daemon takes it in");
    harness.wait_for_window("the window is told", |window| !window.usage.is_empty());
    harness.draw();
    // The week is the one closest to its end.
    let bar = harness.part("usage-claude");
    assert!(bar.size.width > px(0.));
    show(&mut harness, "usage", WIDE_AND_NARROW);
    show_under_the_pointer(&mut harness, "tip-usage", "usage-claude");
}

pub(super) fn zoom_to(harness: &mut Harness, percent: u16) {
    harness.act(|_, _, cx| {
        settings::change(|settings| settings.zoom = zoom::Zoom::percent(percent), cx);
        cx.refresh_windows();
    });
    harness.draw();
    harness.draw();
}

/// Draws the window at several zooms, and checks that a window twice as
/// large at 200% has every part where the one at 100% has it, twice as
/// large: what does not follow the zoom is found by it, whatever it is.
pub(super) fn show_zoomed(harness: &mut Harness, name: &str) {
    /// The lines stay as thin as they are, and a line of words is a whole
    /// number of pixels high: under many of them it adds up.
    const APART: f32 = 24.;
    let everything = |harness: &mut Harness| {
        harness.draw();
        harness.act_for(|window| window.drawn.all())
    };
    harness.act(|window, _, _| window.leave_nothing_to_chance(STONE, 0));
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    let before = everything(harness);
    assert!(before.len() > 5, "{name}: {before:?}");
    harness.resize(width * 2., height * 2.);
    zoom_to(harness, 200);
    let mut wrong = Vec::new();
    for (part, was) in before {
        let is = harness.act_for(|window| window.drawn.at(&part));
        let Some(is) = is else {
            wrong.push(format!("{part} is gone"));
            continue;
        };
        let sides = [
            (was.left(), is.left()),
            (was.top(), is.top()),
            (was.size.width, is.size.width),
            (was.size.height, is.size.height),
        ];
        if sides
            .into_iter()
            .any(|(was, is)| (was * 2. - is).abs() > px(APART))
        {
            wrong.push(format!("{part}: {was:?} became {is:?}"));
        }
    }
    let pictures = std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_some();
    if pictures {
        for (percent, size) in [
            (50, Size::Wide),
            (200, Size::Wide),
            (150, Size::Narrow),
            (300, Size::Narrow),
        ] {
            let (width, height) = size.of();
            harness.resize(width, height);
            zoom_to(harness, percent);
            harness.wait_for_marble();
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(15));
                harness.draw();
            }
            harness.picture(&format!("zoom-{percent}-{name}-{}", size.name()));
        }
    }
    zoom_to(harness, 100);
    harness.resize(width, height);
    assert!(wrong.is_empty(), "{name}:\n{}", wrong.join("\n"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_zoom() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    let agents = super::questions::agents_in(&mut harness, &["merge-together", "fix-tabs"]);
    turn(&mut harness, &agents[1], None);
    let app = path_of(&mut harness, &Place::new("app", ""));
    add_a_worktree(&mut harness, &app, "empty-one");
    show_zoomed(&mut harness, "list");
    harness.click_on("eye");
    show_zoomed(&mut harness, "list-folded");
    harness.click_on("eye");
    open_menu(&mut harness, &place("app", "fix-tabs"));
    show_zoomed(&mut harness, "menu");
    escape(&mut harness);
    let notes = agents[1].clone();
    harness.act(|window, w, cx| window.choose(Action::CloseSession(notes), w, cx));
    show_zoomed(&mut harness, "ask-close");
    escape(&mut harness);
    harness.press("ctrl-shift-n");
    harness.wait_for_window("a task is asked", |window| window.prompt.is_some());
    show_zoomed(&mut harness, "ask-task");
    escape(&mut harness);
    let here = agents[0].clone();
    harness.act(|window, w, cx| window.select(here, w, cx));
    turn(&mut harness, &agents[0], None);
    super::questions::ask(&mut harness, &agents[0], super::questions::merge_together());
    harness.wait_for_window("the question is open", |window| {
        window.side() == Some(crate::workspace::Side::Questions)
    });
    show_zoomed(&mut harness, "question");
    // It goes away where the zoom has it cover the terminal, and comes back.
    for (percent, side) in [(200, None), (100, Some(crate::workspace::Side::Questions))] {
        zoom_to(&mut harness, percent);
        assert_eq!(harness.act_for(Workspace::side), side, "at {percent}%");
    }
    harness.click_on("settings");
    harness.wait_for_window("the settings are shown", |window| window.in_settings);
    show_zoomed(&mut harness, "settings");
    harness.press("escape");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_zoom_of_the_changes() {
    use super::review::{a_worktree_with_changes, all_is_read, open_whole, wait_for_changes};

    let mut harness = Harness::start("printf one; cat");
    let (width, height) = Size::Wide.of();
    harness.resize(width, height);
    a_worktree_with_changes(&mut harness);
    open_whole(&mut harness);
    wait_for_changes(&mut harness, "all of it is read", all_is_read);
    show_zoomed(&mut harness, "changes");
}
