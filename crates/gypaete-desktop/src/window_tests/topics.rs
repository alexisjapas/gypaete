//! The topics of a project on its page (ADR 0066): the graph, the board, and
//! the agents that are seen at work on them (ADR 0067).

use std::path::Path;

use super::decisions::{agent_that_listens, read_and_start, told_to};
use super::gallery::{Size, WIDE_AND_NARROW, client, path_of, show, show_zoomed, turn};
use super::project::{agent_in, is_drawn, open_the_page};
use super::review::{print_draws, type_words};
use super::*;
use crate::tried::Found;

/// A project like this one, half a year from now: its topics by name, with
/// their title, theme, stage, needs, and how many of their steps are done.
const TOPICS: &[(&str, &str, &str, &str, &str, usize, usize)] = &[
    (
        "topics",
        "Topics in files",
        "Following projects",
        "development",
        "",
        3,
        4,
    ),
    (
        "project-page",
        "Project page",
        "Following projects",
        "development",
        "topics",
        4,
        5,
    ),
    (
        "roadmap",
        "Roadmap as a graph",
        "Following projects",
        "design",
        "project-page",
        1,
        5,
    ),
    (
        "home",
        "Home of all projects",
        "Following projects",
        "idea",
        "roadmap",
        0,
        0,
    ),
    ("together", "Merge together", "Review", "shipped", "", 4, 4),
    (
        "second-review",
        "A second agent reviews",
        "Review",
        "trial",
        "together",
        3,
        5,
    ),
    (
        "in-words",
        "Review in words",
        "Review",
        "trial",
        "second-review",
        3,
        5,
    ),
    (
        "small-changes",
        "Small changes merge alone",
        "Review",
        "idea",
        "in-words",
        0,
        0,
    ),
    (
        "link",
        "Link between computers",
        "Computers",
        "shipped",
        "",
        3,
        3,
    ),
    (
        "other",
        "Other computer in the window",
        "Computers",
        "trial",
        "link",
        4,
        5,
    ),
    (
        "main-sync",
        "Main branches in step",
        "Computers",
        "design",
        "other",
        1,
        4,
    ),
    (
        "always-on",
        "A computer always on",
        "Computers",
        "idea",
        "main-sync",
        0,
        0,
    ),
    (
        "afar",
        "Answers from afar",
        "Away from the desk",
        "idea",
        "other",
        0,
        3,
    ),
    (
        "phone",
        "Phone app",
        "Away from the desk",
        "idea",
        "afar, home",
        0,
        4,
    ),
    (
        "alone",
        "Sessions that start alone",
        "Automation",
        "idea",
        "",
        0,
        0,
    ),
    (
        "bots",
        "Bots on a schedule",
        "Automation",
        "idea",
        "alone",
        0,
        0,
    ),
    (
        "safety",
        "Weekly security look",
        "Automation",
        "idea",
        "bots, always-on",
        0,
        0,
    ),
    ("icon", "The icon of the tray", "", "paused", "", 1, 3),
    ("bones", "Falling bones", "", "shipped", "", 2, 2),
];

pub(super) fn write_topic(top: &Path, name: &str, text: &str) {
    let folder = top.join(".gypaete/topics");
    std::fs::create_dir_all(&folder).expect("the folder is made");
    std::fs::write(folder.join(format!("{name}.md")), text).expect("it is written");
}

pub(super) fn commit_topics(top: &Path) {
    git(top, &["add", "--all"]);
    git(
        top,
        &["commit", "--quiet", "--message", "Say what is worked on"],
    );
}

pub(super) fn write_all_topics(top: &Path) {
    for (name, title, theme, stage, needs, done, steps) in TOPICS {
        let mut text = format!("# {title}\n\n- Kind: feature\n- Stage: {stage}\n");
        for (field, value) in [("Theme", theme), ("Needs", needs)] {
            if !value.is_empty() {
                text.push_str(&format!("- {field}: {value}\n"));
            }
        }
        text.push_str("\nSee and answer what the agents ask, away from the desk.\n");
        if *steps > 0 {
            text.push_str("\n## Steps\n\n");
            for step in 0..*steps {
                let done = if step < *done { 'x' } else { ' ' };
                text.push_str(&format!("- [{done}] Something that is seen to be done\n"));
            }
        }
        write_topic(top, name, &text);
    }
    commit_topics(top);
}

/// What its agent uses, as the hook of Claude Code tells it.
fn uses(harness: &mut Harness, tab: &SessionId, doing: &str) {
    harness.report(tab, AgentEvent::new(AgentEventKind::Active).doing(doing));
}

fn start(harness: &mut Harness) -> std::path::PathBuf {
    harness.resize(1160., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    add_a_repository(harness, "app")
}

pub(super) fn wait_for_topics(harness: &mut Harness, name: &str) {
    let name = name.to_owned();
    harness.wait_for_window("the topics are there", move |window| {
        window.topic_says(&name).is_some()
    });
}

fn wait_until_it_says(harness: &mut Harness, topic: &str, says: &str) {
    let (topic, says) = (topic.to_owned(), says.to_owned());
    harness.wait_for_window("the card says it", move |window| {
        window.topic_says(&topic).as_deref() == Some(&says)
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_topics_of_a_project_are_a_graph_and_a_board() {
    let mut harness = Harness::start("printf one; cat");
    let kept = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(kept, cx));
    let app = start(&mut harness);

    // Without topics there is no empty graph.
    open_the_page(&mut harness, "app");
    assert!(!is_drawn(&mut harness, "topics-graph"));
    assert!(!is_drawn(&mut harness, "at-work"));
    show(&mut harness, "topics-none", WIDE_AND_NARROW);
    harness.press("escape");

    write_topic(&app, "a", "# First\n\n- Stage: development\n- Theme: One\n");
    write_topic(
        &app,
        "b",
        "# Second\n\n- Stage: idea\n- Theme: One\n- Needs: a\n",
    );
    write_topic(
        &app,
        "c",
        "# Third\n\n- Stage: idea\n- Theme: Two\n- Needs: b\n",
    );
    write_topic(&app, "d", "# Done\n\n- Stage: shipped\n- Theme: Two\n");
    commit_topics(&app);
    // All of the graph is in sight, over the line of the conversation.
    harness.resize(900., 900.);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "a");
    let says = |harness: &mut Harness, name: &'static str| {
        harness.act_for(move |window| window.topic_says(name).expect("it is there"))
    };
    assert_eq!(says(&mut harness, "a"), "Can go on");
    assert_eq!(says(&mut harness, "b"), "1 thing missing");
    assert_eq!(says(&mut harness, "c"), "2 things missing");
    let shown = |harness: &mut Harness| harness.act_for(|window| window.topic_shown());
    assert_eq!(shown(&mut harness).as_deref(), Some("a"));
    assert!(is_drawn(&mut harness, "topic:c") && !is_drawn(&mut harness, "topic:d"));

    // A click looks at one, which says what to finish first, and leads there.
    harness.click_on("topic:c");
    assert_eq!(shown(&mut harness).as_deref(), Some("c"));
    assert!(is_drawn(&mut harness, "missing:a") && is_drawn(&mut harness, "missing:b"));
    harness.click_on("missing:b");
    assert_eq!(shown(&mut harness).as_deref(), Some("b"));

    // The arrows go from one to the next.
    harness.press("left");
    assert_eq!(shown(&mut harness).as_deref(), Some("a"));
    harness.press("right");
    harness.press("right");
    assert_eq!(shown(&mut harness).as_deref(), Some("c"));

    // What is finished is folded, and unfolded by a click.
    harness.click_on("topics-folded");
    assert!(is_drawn(&mut harness, "topic:d"));
    harness.click_on("topics-folded");
    assert!(!is_drawn(&mut harness, "topic:d"));

    // The same topics on the board, which the next window opens on.
    harness.click_on("topics-board");
    assert!(is_drawn(&mut harness, "topic:c"));
    let (one, other) = harness.act_for(|window| {
        let at = |name: &str| window.drawn.at(name).expect("it is drawn");
        (at("topic:b"), at("topic:c"))
    });
    assert_eq!(one.left(), other.left(), "both are ideas");
    let deadline = Instant::now() + TIMEOUT;
    while !harness.cx.update(|cx| left::kept(cx)).board {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
    harness.reopen_window();
    wait_for_topics(&mut harness, "a");
    let (one, other) = {
        harness.draw();
        harness.act_for(|window| {
            let at = |name: &str| window.drawn.at(name).expect("it is drawn");
            (at("topic:b"), at("topic:c"))
        })
    };
    assert_eq!(one.left(), other.left(), "it is still the board");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn agents_are_seen_at_work_on_their_topics() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "fix", "# Fix it\n\n- Stage: development\n");
    write_topic(&app, "next", "# What is next\n\n- Stage: idea\n");
    commit_topics(&app);
    harness.install_agent("claude");
    let agent = agent_in(&mut harness, "fix", "Fix it");
    let other = agent_in(&mut harness, "elsewhere", "Something else");
    open_the_page(&mut harness, "app");
    wait_until_it_says(&mut harness, "fix", "Can go on");

    // Its card says what it does as it does it, whatever it was before.
    turn(&mut harness, &agent, None);
    wait_until_it_says(&mut harness, "fix", "An agent is on it");
    for doing in ["Reads ADR-0053", "Edits view.rs"] {
        uses(&mut harness, &agent, doing);
        wait_until_it_says(&mut harness, "fix", doing);
    }
    let line = format!("at-work:{agent}");
    assert!(is_drawn(&mut harness, &line));
    // What is on no topic is told besides.
    let apart = format!("at-work:{other}");
    assert!(!is_drawn(&mut harness, &apart));
    turn(&mut harness, &other, None);
    harness.wait_for_window("both are at work", move |window| {
        window.drawn.at(&apart).is_some()
    });
    assert!(harness.act_for(|window| window.is_turning()));

    // A light goes round its card, and round no other, on the graph as on the
    // board. Without animations there is none, and nothing turns.
    for shown in ["topics-board", "topics-graph"] {
        harness.click_on(shown);
        assert!(is_drawn(&mut harness, "light:fix") && !is_drawn(&mut harness, "light:next"));
    }
    harness.act(|window, w, cx| window.set(|settings| settings.animations = false, w, cx));
    harness.draw();
    assert!(!is_drawn(&mut harness, "light:fix"));
    assert!(!harness.act_for(|window| window.is_turning()));
    harness.act(|window, w, cx| window.set(|settings| settings.animations = true, w, cx));
    harness.draw();
    assert!(is_drawn(&mut harness, "light:fix"));

    // Nothing is asked of the daemon once no page shows it.
    harness.click_on(&line);
    let wanted = agent.clone();
    harness.wait_for_window("its terminal is shown", move |window| {
        window.selected() == Some(&wanted) && window.project_shown().is_none()
    });
    // An answer that was waited for comes in, and is the last one.
    uses(&mut harness, &agent, "Runs ls");
    harness.wait_for_window("it is told once", |window| !window.waits_for_what_is_done());
    uses(&mut harness, &agent, "Runs cargo test");
    harness.draw();
    assert!(!harness.act_for(|window| window.waits_for_what_is_done()));
    open_the_page(&mut harness, "app");
    wait_until_it_says(&mut harness, "fix", "Runs cargo test");

    // One that waits, then one that is done.
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::Blocked, "Bash: ls")),
    );
    wait_until_it_says(&mut harness, "fix", "Waits for you");
    assert!(!is_drawn(&mut harness, "light:fix"));
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::TurnEnded, "Done.")),
    );
    wait_until_it_says(&mut harness, "fix", "Can go on");

    // The button goes to the agent there is.
    harness.click_on("topic:fix");
    harness.click_on("topic-agent");
    let wanted = agent.clone();
    harness.wait_for_window("its terminal is shown", move |window| {
        window.selected() == Some(&wanted)
    });

    // Where there is none, one is started, once the user agreed to it.
    open_the_page(&mut harness, "app");
    harness.click_on("topic:next");
    assert!(!is_drawn(&mut harness, "topic-agent"));
    harness.click_on("topic-start");
    let asked = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        (prompt.text().to_owned(), prompt.program())
    });
    assert_eq!(asked.0, "next");
    let [program, dashes, request] = &asked.1[..] else {
        panic!("not an agent and its request: {:?}", asked.1);
    };
    assert!(program.ends_with("claude") && dashes == "--");
    assert!(request.contains("What is next") && request.contains(".gypaete/topics/next.md"));
    show(&mut harness, "topics-start", WIDE_AND_NARROW);
    // It is on that topic whatever the user calls its worktree.
    harness.press("p l a n enter");
    harness.wait_for_window("it is started in its worktree", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.worktree == "plan" && tab.args.iter().any(|arg| arg == "--"))
    });
    open_the_page(&mut harness, "app");
    let there = harness.act_for(|window| {
        let mut tabs = window.sessions.iter();
        let tab = tabs.find(|tab| tab.worktree == "plan");
        tab.expect("it is there").id.clone()
    });
    turn(&mut harness, &there, None);
    wait_until_it_says(&mut harness, "next", "An agent is on it");

    // A second one on that topic is proposed on purpose only, and says so.
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect");
    let proposal = |beside| Proposal {
        name: "ahead".to_owned(),
        summary: "Say what comes after".to_owned(),
        message: "Only what comes after.".to_owned(),
        topic: "next".to_owned(),
        beside,
        ..Proposal::default()
    };
    client.propose(&agent, proposal(false)).expect_err("taken");
    client.propose(&agent, proposal(true)).expect("proposed");
    harness.act(|window, w, cx| window.select(agent.clone(), w, cx));
    harness.wait_for_window("the user sees who is on it", |window| {
        window.drawn.at("proposal-beside").is_some()
    });
    show(&mut harness, "proposal-beside", WIDE_AND_NARROW);
}

/// The whole page, as high as it is.
fn show_whole(harness: &mut Harness, name: &str, sizes: &[(&str, f32, f32)]) {
    for (size, width, height) in sizes {
        harness.resize(*width, *height);
        for theme in ["light", "dark"] {
            harness.wait_for_marble();
            harness.draw();
            harness.draw();
            harness.picture(&format!("{name}-{size}-{theme}"));
            harness.act(|window, _, cx| window.switch_theme(cx));
        }
    }
    harness.resize(1160., 720.);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_topics_of_a_project() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_all_topics(&app);
    harness.install_agent("claude");
    let agents: Vec<SessionId> = [
        ("topics", "Topics in files"),
        ("project-page", "The page of a project"),
        ("roadmap", "The roadmap as a graph"),
        ("main-sync", "Main branches that follow each other"),
        ("quick-fix", "Fix the tabs"),
    ]
    .into_iter()
    .map(|(branch, title)| agent_in(&mut harness, branch, title))
    .collect();
    let there = path_of(&mut harness, &Place::new("app", "project-page"));
    git(
        &there,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "Draw the lanes",
        ],
    );
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "phone");
    let doing = [
        "Edits text.rs",
        "Runs cargo test",
        "",
        "Reads ADR-0053",
        "Runs git diff",
    ];
    for (agent, doing) in agents.iter().zip(doing) {
        turn(&mut harness, agent, None);
        uses(&mut harness, agent, doing);
    }
    let asks = Some((AgentEventKind::Blocked, "Which of the drawings?"));
    turn(&mut harness, &agents[2], asks);
    wait_until_it_says(&mut harness, "roadmap", "Waits for you");
    wait_until_it_says(&mut harness, "main-sync", "Reads ADR-0053");
    harness.act(|window, _, cx| window.choose_topic("phone", cx));

    let whole = [("whole", 1440., 1500.), ("whole-narrow", 760., 2100.)];
    show(
        &mut harness,
        "topics-graph",
        &[Size::Wide, Size::Narrow, Size::Low],
    );
    show_whole(&mut harness, "topics-graph", &whole);
    harness.click_on("topics-board");
    show(&mut harness, "topics-board", WIDE_AND_NARROW);
    show_whole(&mut harness, "topics-board", &whole);
    harness.resize(1440., 1500.);
    harness.click_on("topics-folded");
    show_whole(&mut harness, "topics-board-unfolded", &whole[..1]);
    harness.click_on("topics-graph");
    show_whole(&mut harness, "topics-graph-unfolded", &whole[..1]);
}

/// The topics of a real project: those of this repository, or of the folder
/// that `GYPAETE_TOPICS` names.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_topics_of_a_real_project() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.gypaete/topics");
    let folder = std::env::var_os("GYPAETE_TOPICS").map_or(own, Into::into);
    let files = std::fs::read_dir(&folder).into_iter().flatten().flatten();
    let paths = files.map(|file| file.path());
    let paths: Vec<_> = paths
        .filter(|path| path.extension().is_some_and(|kind| kind == "md"))
        .collect();
    // The sources that `nix flake check` builds from have none of them.
    let Some(first) = paths.first() else {
        return;
    };
    let name_of = |path: &Path| {
        let name = path.file_stem().expect("a name");
        name.to_string_lossy().into_owned()
    };
    let first = name_of(first);
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    for path in &paths {
        let text = std::fs::read_to_string(path).expect("it is read");
        write_topic(&app, &name_of(path), &text);
    }
    commit_topics(&app);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, &first);
    show(&mut harness, "topics-real", WIDE_AND_NARROW);
    show_whole(&mut harness, "topics-real", &[("whole", 1440., 1900.)]);
    harness.click_on("topics-board");
    show_whole(
        &mut harness,
        "topics-real-board",
        &[("whole", 1440., 1900.)],
    );
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_zoom_of_the_page_of_a_project() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    // Few of them: the borders of the cards stay as thin as they are, and
    // add up in a column.
    write_topic(&app, "a", "# First\n\n- Stage: development\n- Theme: One\n");
    let needs = "- Stage: idea\n- Theme: One\n- Needs: a\n";
    write_topic(&app, "b", &format!("# Second\n\n{needs}"));
    write_topic(&app, "c", "# Third\n\n- Stage: idea\n- Theme: Two\n");
    commit_topics(&app);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "a");
    show_zoomed(&mut harness, "topics-graph");
    harness.click_on("topics-board");
    show_zoomed(&mut harness, "topics-board");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn several_topics_are_started_at_once() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "fix", "# Fix it\n\n- Stage: development\n");
    write_topic(&app, "look", "# A look\n\n- Stage: design\n");
    write_topic(&app, "maybe", "# Perhaps\n\n- Stage: idea\n");
    write_topic(&app, "later", "# Later\n\n- Stage: design\n- Needs: fix\n");
    commit_topics(&app);
    harness.install_agent("claude");
    // An agent proposed one of them, and waits for the user.
    let client = client(&harness);
    let create = CreateSession {
        worktree: Some(InWorktree {
            repository: "app".to_owned(),
            branch: "work".to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let by = client.create_session(create).expect("it starts").id;
    let proposal = Proposal {
        name: "fix".to_owned(),
        summary: "Fix it".to_owned(),
        message: "As it says.".to_owned(),
        agent: "claude".to_owned(),
        ..Proposal::default()
    };
    client.propose(&by, proposal).expect("it is proposed");
    harness.wait_for_window("it is proposed", |window| {
        window.sessions.iter().any(|tab| !tab.proposals.is_empty())
    });
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "fix");

    // What lacks something is not there, and an idea is not ticked.
    harness.click_on("topics-several");
    assert!(is_drawn(&mut harness, "start:maybe") && !is_drawn(&mut harness, "start:later"));
    show(&mut harness, "topics-several", WIDE_AND_NARROW);
    harness.click_on("start:look");
    harness.click_on("start:maybe");
    harness.click_on("start-with-Model:Sonnet");
    harness.click_on("start-with-Effort:low");
    harness.press("enter");
    harness.wait_for_window("two are started, in worktrees of their own", |window| {
        let started = |name: &str| window.sessions.iter().any(|tab| tab.worktree == name);
        started("fix") && started("maybe") && !started("look")
    });
    // What was proposed for one of them is not any more, or says who has it:
    // a program that is no agent cannot be told.
    harness.wait_for_window("the proposal follows", |window| {
        let mut proposals = window.sessions.iter().flat_map(|tab| &tab.proposals);
        proposals.all(|one| one.taken_by == "an agent in fix")
    });
    // The page stays, and each was asked with what was chosen.
    assert!(harness.act_for(|window| window.project_shown().is_some()));
    let asked = harness.act_for(|window| {
        let mut tabs = window.sessions.iter();
        let tab = tabs.find(|tab| tab.worktree == "maybe").expect("there");
        tab.args.clone()
    });
    let has = |one: &str, other: &str| {
        asked
            .windows(2)
            .any(|pair| pair[0] == one && pair[1] == other)
    };
    assert!(
        has("--model", "sonnet") && has("--effort", "low"),
        "{asked:?}"
    );
    let request = asked.last().expect("a request");
    assert!(request.contains("maybe.md") && request.contains("what there is to decide"));

    // One that has an agent is not offered again: one topic is left.
    harness.wait_for_window("nothing is left to start at once", |window| {
        window.drawn.at("topics-several").is_none() && window.drawn.at("topics-starting").is_none()
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_should_merge_without_a_conflict_is_ticked_first() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "fix", "# Fix it\n\n- Stage: development\n");
    write_topic(&app, "look", "# A look\n\n- Stage: design\n");
    write_topic(&app, "maybe", "# Perhaps\n\n- Stage: idea\n");
    write_topic(&app, "wheel", "# The wheel\n\n- Stage: design\n");
    commit_topics(&app);
    harness.install_agent("claude");
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "fix");
    let ticked = |window: &Workspace| match &window.said {
        Some(Said::Several(several)) => several.names(),
        _ => Vec::new(),
    };

    // Until it is known, as many as there can be.
    harness.click_on("topics-several");
    harness.wait_for_window("an agent looks at it", |window| {
        window.sessions.iter().any(|tab| tab.name == "Foresees")
    });
    assert_eq!(harness.act_for(ticked).len(), 3);
    show(&mut harness, "topics-several-looking", WIDE_AND_NARROW);

    let foresees = harness.act_for(|window| {
        let mut tabs = window.sessions.iter();
        let tab = tabs.find(|tab| tab.name == "Foresees").expect("there");
        tab.id.clone()
    });
    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect");
    let said = [
        ("fix", ["src/list.rs", "src/keys.rs"]),
        ("look", ["src/look.rs", "src/theme.rs"]),
        ("maybe", ["src/look.rs", "src/voice.rs"]),
        ("wheel", ["src/list.rs", "src/wheel.rs"]),
    ];
    let said = said.map(|(name, files)| gypaete_client::ForeseenTopic {
        name: name.to_owned(),
        files: Some(files.map(str::to_owned).to_vec()),
    });
    client.foreseen(&foresees, said.to_vec()).expect("taken");
    harness.wait_for_window("those that share no file are ticked", move |window| {
        ticked(window).len() == 2
    });
    let is = harness.act_for(ticked);
    assert!(is.contains(&"look".to_owned()) && !is.contains(&"maybe".to_owned()));
    show(&mut harness, "topics-several-known", WIDE_AND_NARROW);

    // The user can tick otherwise, and come back to it.
    harness.click_on("start:maybe");
    show(&mut harness, "topics-several-otherwise", WIDE_AND_NARROW);
    harness.click_on("tick-together");
    assert_eq!(harness.act_for(ticked), is);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn topics_that_are_started_follow_the_choice_of_a_conversation() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "fix", "# Fix it\n\n- Stage: development\n");
    write_topic(&app, "look", "# A look\n\n- Stage: design\n");
    write_topic(&app, "more", "# More\n\n- Stage: design\n");
    commit_topics(&app);
    harness.install_agent("claude");
    harness.act(|window, w, cx| window.set(|settings| settings.conversations = true, w, cx));
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "fix");
    let converses = |window: &Workspace, name: &str| {
        let mut tabs = window.sessions.iter();
        let tab = tabs.find(|tab| tab.worktree == name);
        tab.map(|tab| tab.conversation)
    };

    // Nobody said that the files there can be trusted: its terminal asks.
    harness.click_on("topics-several");
    harness.click_on("start:look");
    harness.click_on("start:more");
    harness.press("enter");
    harness.wait_for_window("it is in its terminal", |window| {
        converses(window, "fix") == Some(false) && window.drawn.at("topics-several").is_some()
    });

    let socket = harness.connector.runtime_dir.daemon_socket();
    let client = Client::connect(&socket, "test", |_| {}).expect("connect");
    let agents = harness.connector.runtime_dir.path().join("agents");
    let trusted = CreateSession {
        cwd: app.to_string_lossy().into_owned(),
        conversation: true,
        trusted: true,
        ..session_to_create(&[agents.join("claude").to_string_lossy().into_owned()])
    };
    client.create_session(trusted).expect("it starts");
    harness.click_on("topics-several");
    harness.press("enter");
    harness.wait_for_window("both are conversations", |window| {
        ["look", "more"]
            .iter()
            .all(|name| converses(window, name) == Some(true))
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn auto_mode_is_asked_for_followed_and_stopped_on_the_page() {
    use gypaete_client::{AutoRun, AutoState, AutoStep, AutoTopic};

    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "fix", "# Fix it\n\n- Stage: development\n");
    write_topic(&app, "look", "# A look\n\n- Stage: design\n");
    write_topic(&app, "maybe", "# Perhaps\n\n- Stage: idea\n");
    write_topic(&app, "later", "# Later\n\n- Stage: design\n- Needs: fix\n");
    commit_topics(&app);
    harness.install_agent("claude");
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "fix");
    let run = |window: &Workspace| {
        let mut worktrees = window.worktrees.iter();
        let main = worktrees.find(|one| one.repository == "app" && one.name.is_empty());
        main.and_then(|main| main.auto.clone()?.run)
    };

    // What needs another one is offered too: it comes in a later batch.
    harness.click_on("topics-auto");
    assert!(is_drawn(&mut harness, "start:later") && is_drawn(&mut harness, "start:maybe"));
    harness.click_on("auto-how:Keep going");
    harness.click_on("auto-most:3");
    show(&mut harness, "topics-auto", WIDE_AND_NARROW);
    // Nothing says how this project is tested: it is refused.
    harness.press("enter");
    harness.wait_for_window("why it cannot run is said", |window| {
        matches!(&window.said, Some(Said::Refusal { why, .. }) if why.contains("is missing"))
    });
    harness.press("escape");

    let check = app.join(".gypaete/check");
    std::fs::write(&check, "#!/bin/sh\n").expect("write the check");
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&check, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    harness.click_on("topics-auto");
    harness.click_on("auto-how:Keep going");
    harness.press("enter");
    harness.wait_for_window("an agent foresees what each would change", |window| {
        run(window).is_some_and(|run| run.keep_going && run.step == AutoStep::Foreseeing)
            && window.sessions.iter().any(|tab| tab.name == "Foresees")
    });
    harness.wait_for_window("the page says so", |window| {
        window.drawn.at("auto-strip").is_some() && window.drawn.at("topics-auto").is_none()
    });

    // How it looks at work, which the daemon says.
    let at_work = harness.act_for(run).expect("it runs");
    let topic = |name: &str, title: &str, state, words: &str| AutoTopic {
        name: name.to_owned(),
        title: title.to_owned(),
        worktree: name.to_owned(),
        state,
        words: words.to_owned(),
    };
    let shown = AutoRun {
        step: AutoStep::Working,
        batch: 2,
        topics: vec![
            topic("a", "The wheel scrolls", AutoState::Merged, ""),
            topic("fix", "Fix it", AutoState::Working, ""),
            topic("b", "A key for it", AutoState::Ready, ""),
            topic(
                "look",
                "A look",
                AutoState::NeedsYou,
                "it asks you: Which of these two?",
            ),
            topic(
                "c",
                "What agents are told",
                AutoState::LeftOut,
                "it changes AGENTS.md, which guards what is merged without you",
            ),
            topic("later", "", AutoState::Later, ""),
        ],
        ..at_work
    };
    harness.act(|window, _, cx| {
        for worktree in &mut window.worktrees {
            if let Some(auto) = &mut worktree.auto
                && worktree.repository == "app"
            {
                auto.run = Some(shown.clone());
            }
        }
        cx.notify();
    });
    show(&mut harness, "topics-auto-runs", WIDE_AND_NARROW);

    harness.click_on("auto-stop");
    harness.wait_for_window("it is over", |window| {
        run(window).is_some_and(|run| run.words.contains("you stopped it"))
    });
    harness.click_on("auto-dismiss");
    harness.wait_for_window("nothing is left of it", |window| {
        run(window).is_none() && window.drawn.at("auto-strip").is_none()
    });
}

/// Nine agents at work at once, each on a topic of its own, on the page of
/// the project.
fn nine_at_work(harness: &mut Harness) {
    let app = start(harness);
    write_all_topics(&app);
    harness.install_agent("claude");
    let topics = [
        "topics",
        "project-page",
        "roadmap",
        "home",
        "second-review",
        "in-words",
        "small-changes",
        "alone",
        "bots",
    ];
    let agents = topics.map(|topic| agent_in(harness, topic, topic));
    open_the_page(harness, "app");
    wait_for_topics(harness, "phone");
    for agent in &agents {
        turn(harness, agent, None);
        uses(harness, agent, "Runs cargo test");
    }
    for topic in topics {
        wait_until_it_says(harness, topic, "Runs cargo test");
    }
    harness.act(|window, _, cx| window.choose_topic("phone", cx));
}

/// The light goes round the cards, and with the animations off it does not.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_nine_agents_at_work() {
    let mut harness = Harness::start("printf one; cat");
    nine_at_work(&mut harness);
    let size = [("whole", 1440., 1100.)];
    for shown in ["topics-graph", "topics-board"] {
        harness.click_on(shown);
        for part in ["a", "b"] {
            show_whole(&mut harness, &format!("at-work-{shown}-{part}"), &size);
            harness.cx.advance_clock(Duration::from_millis(2100));
        }
        harness.act(|window, w, cx| window.set(|settings| settings.animations = false, w, cx));
        show_whole(&mut harness, &format!("at-work-{shown}-still"), &size);
        harness.act(|window, w, cx| window.set(|settings| settings.animations = true, w, cx));
    }
}

/// Prints what the light costs, for `docs/performance.md`: run it alone, in a
/// release build, with `--nocapture`.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_nine_agents_at_work_cost_is_printed() {
    let mut harness = Harness::start("printf one; cat");
    nine_at_work(&mut harness);
    harness.resize(1440., 1100.);
    for shown in ["topics-graph", "topics-board"] {
        harness.click_on(shown);
        for moves in [false, true, false, true] {
            harness.act(move |window, w, cx| {
                window.set(|settings| settings.animations = moves, w, cx);
            });
            print_draws(
                &mut harness,
                &format!("{shown}, animations {moves}"),
                |harness| harness.cx.advance_clock(Duration::from_millis(50)),
            );
        }
    }
}

const LAMP: &str = "\
# Lamp

- Stage: trial

Light the quay.

## Steps

- [x] A box
- [ ] Used at night

## To try

### Light it

- Open: The box on the quay.
- Do: Turn the key.
- Expect: The lamp is lit.

### Put it out

- Do: Turn the key back.
- Expect: It is dark.

## Where it stands

It is there.
";

fn found(harness: &mut Harness) -> Vec<Found> {
    let found = harness.act_for(|window| window.what_was_found());
    found.into_iter().map(|(_, found)| found).collect()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_was_tried_is_given_at_once_to_an_agent() {
    let mut harness = Harness::start("printf one; cat");
    let kept = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(kept, cx));
    let app = start(&mut harness);
    write_topic(&app, "lamp", LAMP);
    write_topic(&app, "later", &LAMP.replace("Stage: trial", "Stage: idea"));
    commit_topics(&app);
    harness.install_agent("claude");
    open_the_page(&mut harness, "app");
    wait_until_it_says(&mut harness, "lamp", "To try \u{b7} 0 of 2");

    // What there is to try comes first. What is not there yet is not tried.
    harness.click_on("topic:later");
    assert!(!is_drawn(&mut harness, "try-works:0"));
    harness.click_on("topic:lamp");
    assert!(is_drawn(&mut harness, "try-works:0") && is_drawn(&mut harness, "try-wrong:1"));
    assert!(is_drawn(&mut harness, "topic-more") && !is_drawn(&mut harness, "tried-give"));
    show(&mut harness, "tries", WIDE_AND_NARROW);

    harness.click_on("try-works:0");
    wait_until_it_says(&mut harness, "lamp", "To try \u{b7} 1 of 2");
    harness.click_on("try-undo:0");
    assert!(found(&mut harness).is_empty());
    harness.click_on("try-works:0");

    // Words that are written are for their box, and nothing is found without
    // one.
    harness.click_on("try-wrong:1");
    assert_eq!(found(&mut harness), [Found::Works]);
    type_words(&mut harness, "It stays lit");
    harness.press("left");
    let wrong = Found::Wrong("It stays lit".to_owned());
    assert_eq!(found(&mut harness), [Found::Works, wrong.clone()]);
    harness.press("escape");
    assert!(!is_drawn(&mut harness, "try-words:1") && is_drawn(&mut harness, "try-undo:1"));
    show(&mut harness, "tries-found", WIDE_AND_NARROW);

    // The next window has them.
    let deadline = Instant::now() + TIMEOUT;
    while harness.cx.update(|cx| left::kept(cx)).tried.len() < 2 {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
    harness.reopen_window();
    harness.resize(1160., 1100.);
    wait_until_it_says(&mut harness, "lamp", "To try \u{b7} 2 of 2");

    // Without an agent, one is started once the user agreed.
    harness.click_on("topic:lamp");
    harness.click_on("tried-give");
    let asked = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        (prompt.text().to_owned(), prompt.program())
    });
    assert_eq!(asked.0, "lamp");
    let request = asked.1.last().expect("a request").clone();
    assert!(request.contains("> Put it out") && request.contains("\n\nIt stays lit\n\n"));
    read_and_start(&mut harness);
    harness.wait_for_window("its agent has it", move |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.worktree == "lamp" && tab.args.last() == Some(&request))
            && window.what_was_found().len() == 1
    });
    // What was wrong is its agent's now, and what works still does.
    assert_eq!(found(&mut harness), [Found::Works]);
    open_the_page(&mut harness, "app");
    harness.click_on("topic:lamp");
    assert!(is_drawn(&mut harness, "tried-given") && !is_drawn(&mut harness, "tried-give"));
    assert!(!is_drawn(&mut harness, "try-works:1"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_was_written_stays_when_the_text_to_try_changes() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "lamp", LAMP);
    commit_topics(&app);
    harness.install_agent("claude");
    open_the_page(&mut harness, "app");
    wait_until_it_says(&mut harness, "lamp", "To try \u{b7} 0 of 2");
    harness.click_on("topic:lamp");
    harness.click_on("try-works:0");
    harness.click_on("try-wrong:1");
    type_words(&mut harness, "It stays lit");
    harness.press("escape");

    // Both are written again: what works is to be tried again, and what is
    // wrong was told to nobody yet.
    let text = LAMP.replace("- Do: Turn", "- Do: Slowly turn");
    assert_ne!(text, LAMP);
    write_topic(&app, "lamp", &text);
    harness.press("escape");
    open_the_page(&mut harness, "app");
    let wrong = Found::Wrong("It stays lit".to_owned());
    let kept = wrong.clone();
    harness.wait_for_window("the text is read again", move |window| {
        let found = window.what_was_found();
        found.len() == 1 && found[0].1 == kept
    });
    wait_until_it_says(&mut harness, "lamp", "To try \u{b7} 0 of 2");
    harness.click_on("topic:lamp");
    assert!(is_drawn(&mut harness, "try-works:0") && is_drawn(&mut harness, "try-works:1"));
    assert!(is_drawn(&mut harness, "try-left:0") && is_drawn(&mut harness, "tried-give"));
    show(&mut harness, "tries-left", WIDE_AND_NARROW);
    harness.resize(1160., 1200.);

    // An agent is given it, with the text it is about.
    harness.click_on("tried-give");
    let request = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        prompt.request.clone()
    });
    assert!(request.contains("> Put it out") && request.contains("\n\nIt stays lit\n\n"));
    harness.press("escape");

    // Or the user takes it back.
    harness.click_on("try-undo-left:0");
    assert!(found(&mut harness).is_empty());
    assert!(!is_drawn(&mut harness, "try-left:0") && !is_drawn(&mut harness, "tried-give"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_was_tried_goes_on_with_the_branch_that_says_it() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "lamp", LAMP);
    commit_topics(&app);
    harness.install_agent("claude");
    let there = app.with_file_name("quay-there");
    let path = there.to_string_lossy().into_owned();
    git(&app, &["worktree", "add", "--quiet", "-b", "quay", &path]);
    let text = LAMP.replace("- Stage: trial\n", "- Stage: trial\n- Branch: quay\n");
    write_topic(
        &there,
        "lamp",
        &text.replace("- Do: Turn", "- Do: Slowly turn"),
    );
    commit_topics(&there);
    open_the_page(&mut harness, "app");
    wait_for_topics(&mut harness, "lamp");
    harness.click_on("topic:lamp");
    harness.wait_for_part("try-works:0");
    harness.click_on("try-works:0");
    harness.click_on("tried-give");
    let (name, request) = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        (prompt.text().to_owned(), prompt.request.clone())
    });
    assert!(request.contains("Slowly turn"), "{request}");
    assert_eq!(name, "quay");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_was_tried_waits_for_the_agent_that_is_there() {
    let mut harness = Harness::start("printf one; cat");
    let app = start(&mut harness);
    write_topic(&app, "lamp", LAMP);
    commit_topics(&app);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "app", "lamp", "Light the quay");
    turn(&mut harness, &agent, None);
    open_the_page(&mut harness, "app");
    wait_until_it_says(&mut harness, "lamp", "An agent is on it");
    harness.click_on("try-works:0");
    harness.click_on("tried-give");
    harness.wait_for_window("it is held", |window| {
        window.drawn.at("tried-given").is_some()
    });
    assert!(harness.act_for(|window| window.naming.is_none()));
    let ended = Some((AgentEventKind::TurnEnded, "Done."));
    turn(&mut harness, &agent, ended);
    let deadline = Instant::now() + TIMEOUT;
    let told = loop {
        let told = told_to(&mut harness, "app", "lamp");
        if told.ends_with('\r') {
            break told;
        }
        assert!(Instant::now() < deadline, "it was not told: {told}");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        told.contains("This works:") && told.contains("> Light it"),
        "{told}"
    );

    // It is written down: nothing is kept of what is there no more.
    let there = path_of(&mut harness, &Place::new("app", "lamp"));
    for top in [&app, &there] {
        let text = LAMP.replace(
            "### Light it\n\n- Open: The box on the quay.\n- Do: Turn the key.\n\
             - Expect: The lamp is lit.\n\n",
            "",
        );
        write_topic(top, "lamp", &text);
    }
    harness.press("escape");
    open_the_page(&mut harness, "app");
    harness.wait_for_window("it is let go", |window| window.what_was_found().is_empty());
}
