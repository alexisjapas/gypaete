//! What waits for the user to decide, in the files of the projects and in
//! what agents ask: the blocks of the pages, the page of a decision, and
//! where an answer goes. The projects are made up.

use std::path::{Path, PathBuf};

use gypaete_client::{Ask, Document, Query};

use super::gallery::{WIDE_AND_NARROW, client, path_of, show, turn};
use super::home::{HARBOR, LANTERN, QUARRY, amend_with_all, ask, make, start, wait_until_read};
use super::project::{agent_of, commit_days_ago, is_drawn};
use super::topics::write_topic;
use super::*;

const RECORD: &str = "docs/adr/0012-lights-at-midnight.md";
const PROPOSED: &str = "\
# ADR-0012: Lights go out at midnight

- Status: Proposed
- Date: 2026-12-30

## Context

**In short.** The lamps of the empty berths go out at midnight, and come back \
when a boat answers. The quay stays lit.

Keeping them lit costs more than the berths bring in winter.

## Decision

- The lamps of a berth follow the register.
- A lamp that fails stays lit.
";

const BOOKINGS: &str = "\
# Bookings

- Stage: development
- Decide: Can a boat book two berths?
  Changes: The owner of a long boat books both sides of a pontoon at once.
  Recommended: Yes, when they touch each other.
  If refused: They call the office, as today.

Who comes, when and for how long.
";

const BOATS: &str = "\
# Boats that answer

- Stage: design
- Decide: Which boat is the first to answer?

The boats in the fog blow their horn when the light finds them.
";

fn write_record(top: &Path, status: &str) {
    std::fs::create_dir_all(top.join("docs/adr")).expect("the folder is made");
    let text = PROPOSED.replace("Status: Proposed", &format!("Status: {status}"));
    std::fs::write(top.join(RECORD), text).expect("it is written");
}

/// Two projects: one has a record that is proposed and a question in a
/// topic, the other a question that nobody explains.
fn make_both(harness: &mut Harness) -> (PathBuf, PathBuf) {
    let harbor = make(harness, &HARBOR);
    write_record(&harbor, "Proposed");
    write_topic(&harbor, "bookings", BOOKINGS);
    amend_with_all(&harbor);
    let lantern = make(harness, &LANTERN);
    write_topic(&lantern, "boats", BOATS);
    amend_with_all(&lantern);
    look_again(harness);
    wait_for_decisions(harness, 3);
    (harbor, lantern)
}

/// The user comes back to the window, long after.
fn look_again(harness: &mut Harness) {
    harness.cx.advance_clock(Duration::from_secs(61));
    harness.act(|window, w, cx| window.read_old_decisions(w, cx));
}

fn wait_for_decisions(harness: &mut Harness, count: usize) {
    harness.wait_for_window("the decisions are known", move |window| {
        window.decisions_told(None).len() == count && window.decisions_are_read()
    });
    harness.draw();
}

fn pill(harness: &mut Harness) -> Option<(String, bool)> {
    harness.act_for(|window| window.pill_in_words())
}

fn gold(words: &str) -> Option<(String, bool)> {
    Some((words.to_owned(), true))
}

fn open_home(harness: &mut Harness, projects: usize) {
    harness.press("ctrl-shift-h");
    harness.wait_for_window("the page is shown", |window| window.home_shown());
    wait_until_read(harness, projects);
}

/// The agent asks to accept the record itself.
fn ask_to_accept(harness: &mut Harness, tab: &SessionId) -> u64 {
    let ask = Ask {
        title: "Accept ADR-0012?".to_owned(),
        context: "The lights at night follow from it.".to_owned(),
        queries: vec![Query {
            text: "Do lights go out at midnight?".to_owned(),
            choices: vec!["Yes".to_owned(), "No".to_owned()],
            ..Query::default()
        }],
        document: Some(Document {
            name: "0012-lights-at-midnight.md".to_owned(),
            text: PROPOSED.to_owned(),
            ..Document::default()
        }),
        replaces: None,
    };
    client(harness).ask(tab, ask).expect("it is asked")
}

fn opens(harness: &mut Harness, asked: &'static str) {
    harness.wait_for_window(asked, |window| {
        window.decision_shown() && window.decision_open().as_deref() == Some(asked)
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_written_waits_to_be_decided_and_is_there_once() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let (harbor, _) = make_both(&mut harness);
    // It is counted before any page is opened.
    assert_eq!(pill(&mut harness), gold("3 to decide"));
    let of_harbor = harness.act_for(|window| window.decisions_told(Some("harbor")));
    assert_eq!(
        of_harbor,
        [
            "Can a boat book two berths?",
            "Accept ADR-0012: Lights go out at midnight?"
        ]
    );
    assert!(is_drawn(&mut harness, "asked:harbor"));
    assert!(is_drawn(&mut harness, "asked:lantern"));

    // An agent asks about the same record: it is still one decision, which
    // is its question.
    harness.install_agent("claude");
    let agent = agent_of(&mut harness, "harbor", "night", "Lights at night");
    turn(&mut harness, &agent, None);
    let question = ask_to_accept(&mut harness, &agent);
    harness.wait_for_window("the question is in its place", |window| {
        let told = window.decisions_told(None);
        told.first()
            .is_some_and(|first| first == "Accept ADR-0012?")
    });
    assert_eq!(pill(&mut harness), gold("3 to decide"));
    open_home(&mut harness, 2);
    let asked = format!("waits:question:{question}");
    assert!(is_drawn(&mut harness, &asked));
    assert!(!is_drawn(&mut harness, &format!("waits:decision:{RECORD}")));

    // Put away, the record waits all the same.
    client(&harness)
        .change_question(question, QuestionChange::PutAway)
        .expect("it is put away");
    harness.wait_for_window("the record is back", |window| {
        let told = window.decisions_told(None);
        told.len() == 3 && !told.iter().any(|asked| asked == "Accept ADR-0012?")
    });
    assert!(is_drawn(&mut harness, &format!("waits:decision:{RECORD}")));

    // Accepted where it is written, it is gone.
    write_record(&harbor, "Accepted");
    amend_with_all(&harbor);
    look_again(&mut harness);
    wait_for_decisions(&mut harness, 2);
    assert_eq!(pill(&mut harness), gold("2 to decide"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_pill_counts_decisions_and_does_not_lose_an_agent_that_stopped() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make(&mut harness, &QUARRY);
    harness.wait_for_window("the files are read", |window| window.decisions_are_read());
    assert_eq!(pill(&mut harness), None);
    harness.install_agent("claude");
    let agent = agent_of(&mut harness, "quarry", "units", "Other units");
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::Blocked, "Bash: ls")),
    );
    harness.wait_for_window("it is said to be stopped", |window| {
        window.pill_in_words() == gold("1 stopped")
    });
    assert!(is_drawn(&mut harness, "waiting"));
    assert!(!is_drawn(&mut harness, "asked:quarry"));
    harness.click_on("waiting");
    assert!(is_drawn(&mut harness, &format!("blocked:{agent}")));
    harness.press("escape");

    // With a decision, the pill says that, and the list behind has both.
    let other = agent_of(&mut harness, "quarry", "table", "The table");
    let question = ask(&mut harness, &other, "Which stones?");
    assert_eq!(pill(&mut harness), gold("1 to decide"));
    assert!(is_drawn(&mut harness, "asked:quarry"));
    harness.click_on("waiting");
    assert!(is_drawn(&mut harness, &format!("blocked:{agent}")));
    assert!(is_drawn(&mut harness, &format!("question:{question}")));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_decision_opens_with_the_mouse_and_with_the_keys() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    open_home(&mut harness, 2);
    harness.press("down down enter");
    opens(&mut harness, "Accept ADR-0012: Lights go out at midnight?");
    harness.press("down");
    opens(&mut harness, "Which boat is the first to answer?");
    // Nobody recommends anything, and there is nothing to read.
    assert!(!is_drawn(&mut harness, "accept"));
    assert!(!is_drawn(&mut harness, "read-decision"));
    assert!(is_drawn(&mut harness, "answer-in-words"));
    harness.press("up up up");
    opens(&mut harness, "Can a boat book two berths?");
    assert!(is_drawn(&mut harness, "accept"));
    harness.press("escape");
    harness.wait_for_window("the page is back", |window| {
        window.home_shown() && !window.decision_shown()
    });

    // From the page of a project, it goes back to that one, and has its
    // decisions only.
    harness.click_on("home-line:harbor");
    harness.wait_for_window("its page is shown", |window| {
        window.project_shown() == Some("harbor") && window.project_told().is_some()
    });
    assert!(is_drawn(&mut harness, "project-waiting"));
    assert!(!is_drawn(
        &mut harness,
        "waits:decision:boats: Which boat is the first to answer?"
    ));
    harness.click_on(&format!("waits:decision:{RECORD}"));
    opens(&mut harness, "Accept ADR-0012: Lights go out at midnight?");
    harness.press("down");
    opens(&mut harness, "Accept ADR-0012: Lights go out at midnight?");
    harness.click_on("read-decision");
    harness.wait_for_window("its document is read", |window| {
        window.is_decision_document_read()
    });
    assert!(is_drawn(&mut harness, "decision-document"));
    harness.press("escape");
    assert!(is_drawn(&mut harness, "decision"));
    harness.click_on("back-to-page");
    harness.wait_for_window("the page of the project is back", |window| {
        window.project_shown() == Some("harbor") && !window.decision_shown()
    });

    // The list under the pill leads there too.
    harness.click_on("waiting");
    harness.click_on(&format!("written:{RECORD}"));
    opens(&mut harness, "Accept ADR-0012: Lights go out at midnight?");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn an_answer_goes_to_the_agent_that_is_on_it() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    let agent = agent_of(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &agent, None);
    harness.wait_for_window("it is at work", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.status == Status::Working)
    });
    wait_for_decisions(&mut harness, 3);
    open_home(&mut harness, 2);
    harness.click_on("waits:decision:bookings: Can a boat book two berths?");
    opens(&mut harness, "Can a boat book two berths?");
    harness.click_on("answer-in-words");
    harness.press("n o t shift-A t space n i g h t");
    let words = |harness: &mut Harness| -> Vec<String> {
        harness.act_for(|window| {
            let replies = window.replies_kept().values();
            replies.map(|reply| reply.words.clone()).collect()
        })
    };
    assert_eq!(words(&mut harness), ["notAt night"]);

    // It is at work: the answer is kept, and can be taken back.
    harness.click_on("accept");
    let is_kept = |window: &Workspace| {
        let mut replies = window.replies_kept().values();
        replies.any(|reply| reply.sent.as_ref().is_some_and(|sent| !sent.given))
    };
    harness.wait_for_window("it is kept", is_kept);
    assert_eq!(pill(&mut harness), gold("2 to decide"));
    harness.click_on("take-back");
    assert_eq!(pill(&mut harness), gold("3 to decide"));
    assert_eq!(words(&mut harness), ["notAt night"]);
    harness.click_on("accept");
    harness.wait_for_window("it is kept", is_kept);

    // Its turn ends: it is given the answer, in its terminal.
    harness.report(
        &agent,
        AgentEvent::new(AgentEventKind::TurnEnded).detail("Done."),
    );
    harness.wait_for_window("it is given", |window| {
        let mut replies = window.replies_kept().values();
        replies.any(|reply| reply.sent.as_ref().is_some_and(|sent| sent.given))
    });
    harness.click_on("show-who-has-it");
    harness.wait_until("the answer is in its terminal", |snapshot| {
        let rows = (0..snapshot.size.rows).map(|row| snapshot.row_text(row));
        let text: String = rows.collect::<Vec<_>>().join("");
        text.contains("I accept") && text.contains("notAt night")
    });
    assert_eq!(pill(&mut harness), gold("2 to decide"));

    // It works, and ends without writing it down: it waits again.
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::TurnEnded, "What?")),
    );
    wait_for_decisions(&mut harness, 3);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn without_an_agent_one_is_started_with_the_answer() {
    let mut harness = Harness::start("printf one; cat");
    let kept = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(kept, cx));
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    open_home(&mut harness, 2);
    harness.click_on(&format!("waits:decision:{RECORD}"));
    harness.click_on("answer-in-words");
    harness.press("y e s");
    harness.press("escape");
    assert!(harness.act_for(|window| window.decision_shown()));
    harness.press("escape");

    // What was written outlives the page, and the window.
    let deadline = Instant::now() + TIMEOUT;
    while harness.cx.update(|cx| left::kept(cx)).replies.is_empty() {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
    harness.reopen_window();
    harness.resize(1160., 720.);
    wait_for_decisions(&mut harness, 3);
    harness.wait_for_window("the page is shown", |window| {
        window.home_shown() && window.agents.iter().any(|agent| agent.installed)
    });
    wait_until_read(&mut harness, 2);
    harness.click_on(&format!("waits:decision:{RECORD}"));
    opens(&mut harness, "Accept ADR-0012: Lights go out at midnight?");
    let kept = harness.act_for(|window| window.replies_kept().clone());
    assert!(is_drawn(&mut harness, "send-words"), "{kept:?}");

    // The user is shown what would be asked, and can say no.
    harness.click_on("accept");
    let request = harness.act_for(|window| {
        let prompt = window.naming.as_ref().expect("a name is asked for");
        assert_eq!(prompt.text(), "decide-0012");
        prompt.program().last().cloned().expect("a request")
    });
    assert!(
        request.contains("I accept") && request.contains("yes"),
        "{request}"
    );
    assert!(request.contains(RECORD), "{request}");
    show(&mut harness, "decide-start", WIDE_AND_NARROW);
    harness.press("escape");
    harness.wait_for_window("nothing is asked", |window| window.naming.is_none());
    assert_eq!(pill(&mut harness), gold("3 to decide"));
    assert!(harness.act_for(|window| {
        let mut replies = window.replies_kept().values();
        replies.any(|reply| reply.words == "yes" && reply.sent.is_none())
    }));

    harness.click_on("accept");
    harness.press("enter");
    harness.wait_for_window("it is started, and has the answer", |window| {
        let mut tabs = window.sessions.iter();
        let tab = tabs.find(|tab| tab.worktree == "decide-0012");
        let mut replies = window.replies_kept().values();
        tab.is_some_and(|tab| {
            replies.any(|reply| reply.sent.as_ref().is_some_and(|sent| sent.to == tab.id))
        })
    });
    assert_eq!(pill(&mut harness), gold("2 to decide"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_what_is_to_be_decided() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    make(&mut harness, &QUARRY);
    harness.install_agent("claude");
    let berths = agent_of(&mut harness, "harbor", "payments", "Payments by the night");
    turn(&mut harness, &berths, None);
    let stopped = agent_of(&mut harness, "lantern", "music", "Music for the storm");
    turn(
        &mut harness,
        &stopped,
        Some((AgentEventKind::Blocked, "Bash: ls")),
    );
    let fog = agent_of(&mut harness, "lantern", "fog", "Fog that moves");
    let path = path_of(&mut harness, &Place::new("lantern", "fog"));
    commit_days_ago(&path, 1, 0, "Move the fog");
    client(&harness)
        .mark_ready(&path.to_string_lossy(), "the fog moves", None)
        .expect("it is ready");
    turn(
        &mut harness,
        &fog,
        Some((AgentEventKind::TurnEnded, "It moves.")),
    );
    let units = agent_of(&mut harness, "quarry", "units", "Other units");
    ask(&mut harness, &units, "Which unit comes first?");
    wait_for_decisions(&mut harness, 4);
    open_home(&mut harness, 3);
    show_whole(&mut harness, "decide-home");
    harness.click_on("waiting");
    show_whole(&mut harness, "decide-list");
    harness.press("escape");
    harness.press("down");
    show_whole(&mut harness, "decide-home-keys");
    harness.click_on("waits:decision:bookings: Can a boat book two berths?");
    show_whole(&mut harness, "decide-open");
    harness.click_on(&format!("decide:{RECORD}"));
    harness.click_on("answer-in-words");
    harness.press("n o t space i n space j u l y");
    show_whole(&mut harness, "decide-open-words");
    harness.click_on("read-decision");
    harness.wait_for_window("its document is read", |window| {
        window.is_decision_document_read()
    });
    show_whole(&mut harness, "decide-document");
    harness.press("escape");
    harness.press("escape");
    harness.click_on("name:harbor");
    harness.wait_for_window("its page is shown", |window| {
        window.project_shown() == Some("harbor") && window.project_told().is_some()
    });
    show_whole(&mut harness, "decide-project");
}

/// The page in the sizes it was drawn in, and in one that is low.
fn show_whole(harness: &mut Harness, name: &str) {
    if std::env::var_os("GYPAETE_SCREENSHOT_DIR").is_none() {
        harness.draw();
        return;
    }
    for (size, width, height) in [
        ("wide", 1440., 1100.),
        ("narrow", 640., 1100.),
        ("low", 900., 340.),
    ] {
        harness.resize(width, height);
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
