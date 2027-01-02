//! What is started from this window on another computer that the user chooses
//! (ADR 0052): a topic, several, what an agent proposes, a worktree, a tab.

use std::path::{Path, PathBuf};

use gypaete_client::AgentInfo;

use super::computers::{Desktop, both_have_app};
use super::gallery::{WIDE_AND_NARROW, show};
use super::project::{is_drawn, open_the_page};
use super::topics::{commit_topics, wait_for_topics, write_topic};
use super::*;

/// The agents the other computer offers, in the place of what is installed
/// where the tests run.
fn offer_there(harness: &mut Harness, agents: Vec<AgentInfo>) {
    harness.act(move |window, _, cx| {
        let mut others = window.others.computers.iter_mut();
        others.next().expect("it is paired").agents = agents;
        cx.notify();
    });
}

/// The same project on two computers, with topics that both have and one that
/// is only here, and an agent on each.
fn two_computers(harness: &mut Harness) -> (Client, Desktop, PathBuf, PathBuf) {
    harness.resize(1160., 720.);
    let (here, desktop, mine, theirs) = both_have_app(harness);
    for (name, title) in [("fix", "Fix it"), ("look", "A look"), ("more", "More")] {
        write_topic(&mine, name, &format!("# {title}\n\n- Stage: design\n"));
    }
    commit_topics(&mine);
    git(&theirs, &["pull", "--quiet", "--ff-only"]);
    write_topic(&mine, "late", "# Late\n\n- Stage: design\n");
    commit_topics(&mine);
    harness.install_agent("claude");
    let agents = harness.act_for(|window| window.agents.clone());
    offer_there(harness, agents);
    (here, desktop, mine, theirs)
}

/// The sessions of the other computer, as its own daemon tells them.
fn started_there(desktop: &Desktop) -> Vec<(String, Vec<String>)> {
    let sessions = desktop.client.list_sessions().expect("its sessions");
    sessions
        .into_iter()
        .map(|tab| (tab.worktree, tab.args))
        .collect()
}

fn wait_for_a_worktree(harness: &mut Harness, repository: &'static str, name: &'static str) {
    harness.wait_for_window("it is started", move |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.repository == repository && tab.worktree == name)
    });
}

/// The repository the worktree that is being named would be one of.
fn named_in(harness: &mut Harness) -> Option<String> {
    harness.act_for(|window| Some(window.naming.as_ref()?.repository.clone()))
}

fn has_topics_there(harness: &mut Harness) {
    harness.wait_for_window("its topics are told", |window| {
        window.lacks_topic("desktop/app", "late") && !window.lacks_topic("desktop/app", "fix")
    });
}

fn head(top: &Path, branch: &str) -> String {
    git_says(top, &["rev-parse", branch])
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_topic_is_started_on_the_computer_that_is_chosen() {
    let mut harness = Harness::start("printf one; cat");
    let (here, desktop, mine, theirs) = two_computers(&mut harness);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "late");

    // It is this computer unless another is chosen, with a click or Tab.
    harness.act(|window, _, cx| window.choose_topic("fix", cx));
    harness.click_on("topic-start");
    assert_eq!(named_in(&mut harness).as_deref(), Some("app"));
    harness.click_on("start-on:desktop");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    harness.press("tab");
    assert_eq!(named_in(&mut harness).as_deref(), Some("app"));
    harness.press("tab");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    has_topics_there(&mut harness);
    show(&mut harness, "start-elsewhere", WIDE_AND_NARROW);
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "desktop/app", "fix");
    let started = started_there(&desktop);
    assert_eq!(started.len(), 1, "{started:?}");
    let request = started[0].1.last().expect("it is asked something");
    assert!(request.contains(".gypaete/topics/fix.md"), "{request}");
    assert_eq!(here.list_sessions().expect("those here").len(), 1);
    // It started from the main branch of that computer.
    assert_eq!(head(&theirs, "fix"), head(&theirs, "main"));
    assert_ne!(head(&theirs, "main"), head(&mine, "main"));

    // A topic that computer does not have yet is not started there.
    open_the_page(&mut harness, "app");
    harness.act(|window, _, cx| window.choose_topic("late", cx));
    harness.click_on("topic-start");
    harness.click_on("start-on:desktop");
    has_topics_there(&mut harness);
    show(&mut harness, "start-elsewhere-late", WIDE_AND_NARROW);
    harness.press("enter");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    assert_eq!(started_there(&desktop).len(), 1);
    harness.click_on("start-on:This computer");
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "app", "late");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn several_topics_are_started_on_the_computer_that_is_chosen() {
    let mut harness = Harness::start("printf one; cat");
    let (here, desktop, _, _) = two_computers(&mut harness);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "late");
    harness.click_on("topics-several");
    harness.click_on("start:look");
    harness.click_on("start-with-Model:Sonnet");
    harness.press("tab");
    has_topics_there(&mut harness);
    show(&mut harness, "several-elsewhere", WIDE_AND_NARROW);
    harness.resize(600., 640.);
    let start = harness.part("agree");
    assert!(start.bottom() < gpui::px(640.), "{start:?}");
    harness.resize(1160., 720.);
    // What it lacks cannot be ticked.
    harness.click_on("start:late");
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "desktop/app", "fix");
    wait_for_a_worktree(&mut harness, "desktop/app", "more");
    harness.wait_for_window("it is over", |window| {
        window.drawn.at("topics-starting").is_none()
    });
    let mut started = started_there(&desktop);
    started.sort();
    let names: Vec<&str> = started.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["fix", "more"]);
    assert!(
        started[0].1.iter().any(|arg| arg == "sonnet"),
        "{started:?}"
    );
    // Only the one that looks at which should merge together runs here.
    let sessions = here.list_sessions().expect("those here");
    let others = sessions.iter().filter(|tab| tab.name != "Foresees");
    assert_eq!(others.count(), 1, "{sessions:?}");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn nothing_is_started_before_the_other_computer_said_which_topics_it_has() {
    let mut harness = Harness::start("printf one; cat");
    let (_here, desktop, _, _) = two_computers(&mut harness);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "late");

    // Enter right after Tab, for a topic that only this computer has.
    harness.act(|window, _, cx| window.choose_topic("late", cx));
    harness.click_on("topic-start");
    harness.press("tab enter");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    has_topics_there(&mut harness);
    harness.press("enter");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    harness.press("escape");

    // The same for several: it is asked as if for the first time.
    harness.act(|window, _, _| window.forget_what_was_told("desktop/app"));
    harness.click_on("topics-several");
    harness.press("tab enter");
    assert!(harness.act_for(|window| matches!(window.said, Some(Said::Several(_)))));
    has_topics_there(&mut harness);
    assert!(started_there(&desktop).is_empty());
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "desktop/app", "fix");
    let started = started_there(&desktop);
    assert!(
        started.iter().all(|(name, _)| name != "late"),
        "{started:?}"
    );
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_an_agent_proposes_is_started_on_the_computer_that_is_chosen() {
    let mut harness = Harness::start("printf one; cat");
    let (here, desktop, _, theirs) = two_computers(&mut harness);
    // That name is taken there, by a branch that has no worktree.
    git(&theirs, &["branch", "falling-bones"]);
    let create = CreateSession {
        worktree: Some(InWorktree {
            repository: "app".to_owned(),
            branch: "work".to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let by = here.create_session(create).expect("it starts").id;
    let proposal = Proposal {
        name: "falling-bones".to_owned(),
        summary: "Animate the bones".to_owned(),
        message: "Draw them first.".to_owned(),
        agent: "claude".to_owned(),
        model: "opus".to_owned(),
        effort: "high".to_owned(),
        ..Proposal::default()
    };
    here.propose(&by, proposal).expect("it is proposed");
    harness.wait_for_window("it is proposed", |window| {
        window.sessions.iter().any(|tab| !tab.proposals.is_empty())
    });
    harness.act(|window, w, cx| window.select(by.clone(), w, cx));
    harness.click_on("change-proposal");
    harness.click_on("choose-Computer:desktop");
    // A model that only that one has does not come back with the proposal.
    let agents = harness.act_for(|window| window.agents.clone());
    let mut with_a_model = agents.clone();
    for agent in &mut with_a_model {
        if agent.name == "claude" {
            let mut only_there = agent.models[0].clone();
            only_there.name = "nimbus".to_owned();
            only_there.label = "Nimbus".to_owned();
            agent.models.push(only_there);
        }
    }
    offer_there(&mut harness, with_a_model);
    harness.click_on("choose-Model:Nimbus");
    assert!(is_drawn(&mut harness, "choose-proposed"));
    harness.click_on("choose-Computer:This computer");
    assert!(!is_drawn(&mut harness, "choose-proposed"));
    harness.click_on("choose-Computer:desktop");
    offer_there(&mut harness, agents);
    harness.click_on("choose-Model:Opus");
    show(&mut harness, "proposal-elsewhere", WIDE_AND_NARROW);
    harness.press("escape");
    harness.click_on("start-proposal");
    wait_for_a_worktree(&mut harness, "desktop/app", "falling-bones-2");
    harness.wait_for_window("it is not proposed any more", |window| {
        window.sessions.iter().all(|tab| tab.proposals.is_empty())
    });
    let started = started_there(&desktop);
    assert_eq!(started.len(), 1, "{started:?}");
    let args = &started[0].1;
    assert_eq!(args.last().map(String::as_str), Some("Draw them first."));
    assert!(args.iter().any(|arg| arg == "opus"), "{args:?}");
    assert_eq!(here.list_sessions().expect("those here").len(), 2);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_cannot_be_chosen_says_why() {
    let mut harness = Harness::start("printf one; cat");
    let (_here, mut desktop, _, _) = two_computers(&mut harness);

    // A project it does not have.
    add_a_repository(&mut harness, "alone");
    harness.click_on("new-worktree:alone");
    harness.wait_for_window("a name is proposed", |window| window.naming.is_some());
    assert!(!is_drawn(&mut harness, "start-on:desktop"));
    show(&mut harness, "start-not-there", WIDE_AND_NARROW);
    harness.press("escape");

    // An agent is to be asked, and it has none.
    let agents = harness.act_for(|window| window.agents.clone());
    offer_there(&mut harness, Vec::new());
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "late");
    harness.act(|window, _, cx| window.choose_topic("fix", cx));
    harness.click_on("topic-start");
    harness.click_on("start-on:desktop");
    harness.press("tab");
    assert_eq!(named_in(&mut harness).as_deref(), Some("app"));
    harness.press("escape");

    // It stops answering once it was chosen.
    offer_there(&mut harness, agents);
    harness.click_on("topic-start");
    harness.click_on("start-on:desktop");
    desktop.stop();
    harness.wait_for_window("it does not answer", |window| {
        !window.answers("desktop/app")
    });
    harness.press("enter");
    assert_eq!(named_in(&mut harness).as_deref(), Some("desktop/app"));
    show(&mut harness, "start-away", WIDE_AND_NARROW);
    harness.press("tab");
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "app", "fix");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_and_a_tab_are_opened_on_the_other_computer() {
    let mut harness = Harness::start("printf one; cat");
    let (here, desktop, _, _) = two_computers(&mut harness);

    // The "+" of the repository asks for a name, which is free there.
    harness.click_on("new-worktree:app");
    harness.wait_for_window("a name is proposed", |window| window.naming.is_some());
    harness.click_on("start-on:desktop");
    let name = harness.agree_to_the_name();
    harness.wait_for_window("it is there", |window| {
        window.place.repository == "desktop/app" && window.selected().is_some()
    });
    assert_eq!(started_there(&desktop)[0].0, name);

    // The "+" of the tabs of a main working tree offers the other one.
    harness.act(|window, w, cx| window.select_place(Place::new("app", ""), w, cx));
    harness.click_on("new-tab");
    let labels = harness.act_for(|window| {
        let menu = window.menu.as_ref().expect("a menu is open");
        menu.actions.iter().map(Action::label).collect::<Vec<_>>()
    });
    assert!(
        labels.starts_with(&["Terminal".to_owned(), "Claude Code".to_owned()]),
        "{labels:?}"
    );
    assert!(
        labels.contains(&"Claude Code on desktop".to_owned()),
        "{labels:?}"
    );
    show(&mut harness, "tab-elsewhere", WIDE_AND_NARROW);
    harness.act(|window, w, cx| {
        let action = Action::NewTab {
            place: Place::new("desktop/app", ""),
            runs: Runs::Terminal,
        };
        window.choose(action, w, cx);
    });
    harness.wait_for_window("a terminal runs there", |window| {
        let main = Place::new("desktop/app", "");
        window.sessions.iter().any(|tab| main.holds(tab))
    });
    assert_eq!(here.list_sessions().expect("those here").len(), 1);

    // A task that is typed goes there too.
    harness.act(|window, w, cx| window.ask_for_task(Some("app".to_owned()), w, cx));
    harness.wait_for_window("a task is asked for", |window| window.prompt.is_some());
    harness.click_on("start-on:desktop");
    show(&mut harness, "task-elsewhere", WIDE_AND_NARROW);
    review::type_words(&mut harness, "typed cat");
    harness.press("enter");
    wait_for_a_worktree(&mut harness, "desktop/app", "typed");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn auto_mode_runs_on_the_computer_that_is_chosen() {
    use std::os::unix::fs::PermissionsExt as _;

    let mut harness = Harness::start("printf one; cat");
    let (here, _desktop, mine, theirs) = two_computers(&mut harness);
    let add_a_check = |top: &Path| {
        let check = top.join(".gypaete/check");
        std::fs::write(&check, "#!/bin/sh\n").expect("write the check");
        std::fs::set_permissions(&check, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    };
    let run_of = |window: &Workspace, repository: &str| {
        let mut worktrees = window.worktrees.iter();
        let main = worktrees.find(|one| one.repository == repository && one.name.is_empty());
        main.and_then(|main| main.auto.clone()?.run)
    };
    // How the project is tested is said here only: it is refused there.
    add_a_check(&mine);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "late");
    harness.click_on("topics-auto");
    harness.click_on("start-on:desktop");
    has_topics_there(&mut harness);
    harness.press("enter");
    harness.wait_for_window("why it cannot run is said", |window| {
        matches!(&window.said, Some(Said::Refusal { why, .. }) if why.contains("is missing"))
    });
    harness.press("escape");

    add_a_check(&theirs);
    // Its daemon starts the agent that looks first, from where it has it.
    let folder = harness.connector.runtime_dir.path();
    let agents = folder.join("computers/desktop/agents");
    std::fs::create_dir_all(&agents).expect("create a directory");
    std::fs::copy(folder.join("agents/claude"), agents.join("claude")).expect("install it there");
    harness.click_on("topics-auto");
    harness.click_on("start-on:desktop");
    has_topics_there(&mut harness);
    show(&mut harness, "auto-elsewhere-asked", WIDE_AND_NARROW);
    harness.press("enter");
    harness.wait_for_window("it runs there", move |window| {
        run_of(window, "desktop/app").is_some() && window.drawn.at("auto-strip").is_some()
    });
    assert!(harness.act_for(move |window| run_of(window, "app").is_none()));
    show(&mut harness, "auto-elsewhere", WIDE_AND_NARROW);
    harness.click_on("auto-stop");
    harness.wait_for_window("it is over", move |window| {
        run_of(window, "desktop/app").is_some_and(|run| run.words.contains("you stopped it"))
    });
    assert_eq!(here.list_sessions().expect("those here").len(), 1);
}
