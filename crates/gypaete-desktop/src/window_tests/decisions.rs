//! What waits for the user to decide, in the files of the projects and in
//! what agents ask: the blocks of the pages, the page of a decision, and
//! where an answer goes. The projects are made up.

use std::path::{Path, PathBuf};

use gypaete_client::{
    AnswerDecision, AnswerStep, Ask, DecisionChoice, Document, Query, QueryAnswer, QuestionStep,
};

use super::gallery::{WIDE_AND_NARROW, client, path_of, show, show_zoomed, turn};
use super::home::{HARBOR, LANTERN, QUARRY, amend_with_all, ask, make, start, wait_until_read};
use super::project::{agent_of, agent_that, commit_days_ago, is_drawn};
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

const ON_BERTHS: &str = "waits:decision:bookings: Can a boat book two berths?";

/// An agent that shows the line Claude Code takes its requests on, always
/// empty, and keeps what it is told beside its worktree.
pub(super) fn agent_that_listens(
    harness: &mut Harness,
    repository: &str,
    branch: &str,
    title: &str,
) -> SessionId {
    let rule = "─".repeat(40);
    let does = format!(
        "stty raw -echo\nprintf '\\033]0;{title}\\007\\033[?2004h{rule}\\r\\n❯ \
         \\r\\n{rule}\\033[2;3H'\nexec cat >\"$PWD.told\""
    );
    let agent = agent_that(harness, repository, branch, title, &does);
    wait_for_answers(harness, &[]);
    agent
}

/// What such an agent was told so far.
pub(super) fn told_to(harness: &mut Harness, repository: &str, worktree: &str) -> String {
    let path = path_of(harness, &Place::new(repository, worktree));
    let mut told = path.into_os_string();
    told.push(".told");
    std::fs::read_to_string(told).unwrap_or_default()
}

/// Waits until the answers are at these steps, in short.
fn wait_for_answers(harness: &mut Harness, steps: &'static [&'static str]) {
    let in_short = |step: &AnswerStep| match step {
        AnswerStep::Held(_) => "held",
        AnswerStep::Written => "written",
        AnswerStep::Taken => "taken",
        AnswerStep::Back(_) => "back",
    };
    harness.wait_for_window("the answers are as far as expected", move |window| {
        let given = window.answers_given();
        given.iter().map(in_short).eq(steps.iter().copied())
    });
    harness.draw();
}

fn wait_for_step(harness: &mut Harness, question: u64, step: &QuestionStep) {
    let client = client(harness);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let list = client.list_questions().expect("listed");
        let known = list.questions.iter().find(|known| known.id == question);
        if known.is_some_and(|known| known.step == *step) {
            harness.draw();
            return;
        }
        assert!(Instant::now() < deadline, "it is not {step:?}: {known:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Presses Enter until the request was read to its end and its agent is started.
/// Returns how many times.
pub(super) fn read_and_start(harness: &mut Harness) -> usize {
    let mut times = 0;
    while harness.act_for(|window| window.naming.is_some()) {
        assert!(times < 50, "it is never read");
        harness.press("enter");
        times += 1;
    }
    times
}

/// Opens the decision on the berths from the page of all projects.
fn open_berths(harness: &mut Harness) {
    if !harness.act_for(|window| window.home_shown()) {
        open_home(harness, 2);
    }
    harness.click_on(ON_BERTHS);
    opens(harness, "Can a boat book two berths?");
}

/// The agent on the bookings has the answer to what they ask, and works.
fn accepted_and_at_work(harness: &mut Harness) -> SessionId {
    start(harness);
    make_both(harness);
    harness.install_agent("claude");
    let agent = agent_that_listens(harness, "harbor", "bookings", "Book a berth");
    turn(harness, &agent, Some((AgentEventKind::TurnEnded, "Ready.")));
    open_berths(harness);
    harness.click_on("accept");
    wait_for_answers(harness, &["written"]);
    turn(harness, &agent, None);
    wait_for_answers(harness, &["taken"]);
    assert_eq!(pill(harness), gold("2 to decide"));
    agent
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
    git(&harbor, &["add", "--all"]);
    commit_days_ago(&harbor, 1, 0, "Accept it");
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
    let agent = agent_that_listens(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &agent, None);
    harness.wait_for_window("it is at work", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.status == Status::Working)
    });
    wait_for_decisions(&mut harness, 3);
    open_berths(&mut harness);
    harness.click_on("answer-in-words");
    harness.press("n o t shift-A t space n i g h t");
    let words = |harness: &mut Harness| harness.act_for(|window| window.words_kept());
    assert_eq!(words(&mut harness), ["notAt night"]);

    // It is at work: the daemon keeps the answer, which can be taken back.
    harness.click_on("accept");
    wait_for_answers(&mut harness, &["held"]);
    assert_eq!(pill(&mut harness), gold("2 to decide"));
    assert!(words(&mut harness).is_empty());
    harness.click_on("take-back");
    wait_for_answers(&mut harness, &[]);
    assert_eq!(pill(&mut harness), gold("3 to decide"));
    assert_eq!(words(&mut harness), ["notAt night"]);
    harness.click_on("accept");
    wait_for_answers(&mut harness, &["held"]);

    // Its turn ends: it is given the answer, with what the user had before
    // them and nothing else.
    let ended = AgentEvent::new(AgentEventKind::TurnEnded).detail("Done.");
    harness.report(&agent, ended);
    wait_for_answers(&mut harness, &["written"]);
    assert_eq!(pill(&mut harness), gold("2 to decide"));
    let told = told_to(&mut harness, "harbor", "bookings");
    let (line, besides) = told.split_once("\u{1b}[200~").expect("two parts");
    assert!(line.starts_with("I decided something"), "{told}");
    assert!(!line.contains("berths"), "{told}");
    assert!(besides.starts_with("I accept what is recommended below."));
    for part in [
        "notAt night",
        "> Can a boat book two berths?",
        "> Recommended: Yes, when they touch each other.",
    ] {
        assert!(besides.contains(part), "{told}");
    }

    // It works, and ends without writing it down: it waits again, with what
    // the user wrote.
    turn(
        &mut harness,
        &agent,
        Some((AgentEventKind::TurnEnded, "What?")),
    );
    wait_for_answers(&mut harness, &["back"]);
    wait_for_decisions(&mut harness, 3);
    assert!(is_drawn(&mut harness, "came-back"));
    assert!(is_drawn(&mut harness, "accept"));
    harness.click_on("answer-in-words");
    harness.press("shift-!");
    assert_eq!(words(&mut harness), ["notAt night!"]);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn an_answer_is_out_while_its_agent_works_whatever_the_window_sees() {
    let mut harness = Harness::start("printf one; cat");
    let agent = accepted_and_at_work(&mut harness);

    // It asks for a permission: it has the answer still, also for a window
    // that opens meanwhile.
    let blocked = AgentEvent::new(AgentEventKind::Blocked).detail("Bash: ls");
    harness.report(&agent, blocked);
    harness.wait_for_window("it is blocked", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.status == Status::Waiting)
    });
    assert_eq!(pill(&mut harness), gold("2 to decide"));
    harness.reopen_window();
    harness.resize(1160., 720.);
    wait_for_answers(&mut harness, &["taken"]);
    wait_for_decisions(&mut harness, 2);

    // Its turn ends from there, and nothing was written down.
    let ended = AgentEvent::new(AgentEventKind::TurnEnded).detail("No.");
    harness.report(&agent, ended.clone());
    wait_for_answers(&mut harness, &["back"]);
    wait_for_decisions(&mut harness, 3);

    // Answered again, it ends while the window has no daemon to hear of it.
    open_berths(&mut harness);
    harness.click_on("refuse");
    wait_for_answers(&mut harness, &["written"]);
    turn(&mut harness, &agent, None);
    wait_for_answers(&mut harness, &["taken"]);
    harness.stop_daemon();
    harness.wait_for_window("disconnected", |window| window.disconnected().is_some());
    harness.start_daemon();
    let other = client(&harness);
    let deadline = Instant::now() + TIMEOUT;
    while !(other.list_sessions().expect("listed").iter()).any(|tab| tab.id == agent) {
        assert!(Instant::now() < deadline, "its host does not come back");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.report(&agent, ended);
    harness.press("y");
    harness.wait_for_window("connected", |window| window.disconnected().is_none());
    wait_for_answers(&mut harness, &["back"]);
    wait_for_decisions(&mut harness, 3);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn an_answer_comes_back_when_its_agent_is_gone() {
    let mut harness = Harness::start("printf one; cat");
    let agent = accepted_and_at_work(&mut harness);
    // Its tab stays.
    harness.report(&agent, AgentEvent::new(AgentEventKind::Ended));
    wait_for_answers(&mut harness, &["back"]);
    wait_for_decisions(&mut harness, 3);
    assert!(harness.act_for(|window| window.sessions.iter().any(|tab| tab.id == agent)));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_changed_since_it_was_read_is_asked_again() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let (harbor, _) = make_both(&mut harness);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &agent, None);
    open_berths(&mut harness);
    harness.click_on("accept");
    wait_for_answers(&mut harness, &["held"]);
    let path = path_of(&mut harness, &Place::new("harbor", "bookings"));
    let otherwise = BOOKINGS.replace("Yes, when they touch each other.", "No, never.");
    write_topic(&path, "bookings", &otherwise);
    let ended = AgentEvent::new(AgentEventKind::TurnEnded).detail("Done.");
    harness.report(&agent, ended);
    wait_for_answers(&mut harness, &["back"]);
    wait_for_decisions(&mut harness, 3);
    assert_eq!(told_to(&mut harness, "harbor", "bookings"), "");
    assert!(is_drawn(&mut harness, "came-back"));

    // An agent that is about to be started is not either.
    harness.click_on(&format!("decide:{RECORD}"));
    harness.click_on("accept");
    assert!(harness.act_for(|window| window.naming.is_some()));
    write_record(&harbor, "Proposed, again");
    look_again(&mut harness);
    harness.wait_for_window("it is said", |window| {
        window.naming.is_none() && matches!(window.said, Some(Said::Refusal { .. }))
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn no_agent_is_started_for_what_was_answered_meanwhile() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "harbor", "lights", "Light the quay");
    turn(&mut harness, &agent, None);
    open_home(&mut harness, 2);
    harness.click_on(&format!("waits:decision:{RECORD}"));
    harness.click_on("answer-in-words");
    harness.press("y e s");
    harness.click_on("accept");
    assert!(harness.act_for(|window| window.naming.is_some()));

    // Another window gives it to an agent, while this one asks for a name.
    let other = client(&harness);
    let written = other.read_decisions("harbor", &[]).expect("read").decisions;
    let decision = written.into_iter().find(|one| one.document == RECORD);
    let answer = AnswerDecision {
        decision: decision.expect("it is there"),
        elsewhere: false,
        choice: DecisionChoice::Accept,
        words: String::new(),
        to: agent.clone(),
        told: "I accept.".to_owned(),
        given: true,
    };
    other.decide(answer).expect("it is taken");
    wait_for_answers(&mut harness, &["taken"]);
    assert!(harness.act_for(|window| window.naming.is_some()));
    let tabs = harness.act_for(|window| window.sessions.len());
    read_and_start(&mut harness);
    assert!(harness.act_for(|window| matches!(window.said, Some(Said::Refusal { .. }))));
    assert_eq!(harness.act_for(|window| window.words_kept()), ["yes"]);
    assert_eq!(harness.act_for(|window| window.sessions.len()), tabs);
    let worktrees = other.list_worktrees("harbor").expect("listed");
    assert!(!worktrees.iter().any(|known| known.name == "decide-0012"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn two_windows_give_an_answer_once() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &agent, None);
    open_berths(&mut harness);
    harness.click_on("accept");
    wait_for_answers(&mut harness, &["held"]);
    let connector = harness.connector.clone();
    let first = harness.window;
    harness.window = open_window(&mut harness.cx, &connector, &Options::default());
    harness.resize(1160., 720.);
    wait_for_answers(&mut harness, &["held"]);
    wait_for_decisions(&mut harness, 2);

    // Neither window has to be there for it to be given.
    for window in [first, harness.window] {
        harness
            .cx
            .update_window(window.into(), |_, window, _| window.remove_window())
            .expect("window is open");
    }
    harness.cx.run_until_parked();
    let ended = AgentEvent::new(AgentEventKind::TurnEnded).detail("Done.");
    harness.report(&agent, ended);
    let path = client(&harness).list_worktrees("harbor").expect("listed");
    let path = path.iter().find(|known| known.name == "bookings");
    let told = format!("{}.told", path.expect("it is there").path);
    let deadline = Instant::now() + TIMEOUT;
    while !std::fs::read_to_string(&told).is_ok_and(|told| told.ends_with('\r')) {
        assert!(Instant::now() < deadline, "it was not told");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.window = open_window(&mut harness.cx, &connector, &Options::default());
    wait_for_answers(&mut harness, &["written"]);
    let told = std::fs::read_to_string(&told).expect("it was told");
    assert_eq!(told.matches("I accept").count(), 1, "{told}");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn two_questions_about_a_record_are_answered_apart() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let harbor = make(&mut harness, &HARBOR);
    write_record(&harbor, "Proposed");
    let link = format!("../../{RECORD}");
    let topic = format!(
        "# Bookings\n\n- Stage: development\n- Decide: [Do we accept it?]({link})\n- Decide: \
         [At which hour, then?]({link})\n\nWho comes.\n"
    );
    write_topic(&harbor, "bookings", &topic);
    amend_with_all(&harbor);
    look_again(&mut harness);
    wait_for_decisions(&mut harness, 2);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "harbor", "bookings", "Book a berth");
    turn(&mut harness, &agent, None);
    open_home(&mut harness, 1);
    harness.click_on("waits:decision:bookings: At which hour, then?");
    opens(&mut harness, "At which hour, then?");
    harness.press("up");
    opens(&mut harness, "Do we accept it?");
    harness.click_on("accept");
    wait_for_answers(&mut harness, &["held"]);
    let left = harness.act_for(|window| window.decisions_told(None));
    assert_eq!(left, ["At which hour, then?"]);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_record_waits_again_when_the_answer_to_its_question_was_not_written_down() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    let agent = agent_that_listens(&mut harness, "harbor", "night", "Lights at night");
    turn(&mut harness, &agent, None);
    let question = ask_to_accept(&mut harness, &agent);
    harness.wait_for_window("the question is in its place", |window| {
        let told = window.decisions_told(None);
        told.first()
            .is_some_and(|first| first == "Accept ADR-0012?")
    });
    let yes = QueryAnswer {
        choice: Some(0),
        note: String::new(),
    };
    client(&harness)
        .answer(question, vec![yes], Some(agent.clone()))
        .expect("answered");
    let ended = AgentEvent::new(AgentEventKind::TurnEnded).detail("Something else.");
    harness.report(&agent, ended.clone());
    wait_for_decisions(&mut harness, 2);
    wait_for_step(&mut harness, question, &QuestionStep::Written);
    turn(&mut harness, &agent, None);
    wait_for_step(&mut harness, question, &QuestionStep::Taken);
    assert_eq!(pill(&mut harness), gold("2 to decide"));
    harness.report(&agent, ended);
    wait_for_decisions(&mut harness, 3);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn two_agents_are_started_for_two_answers() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    harness.install_agent("claude");
    let about = |key: &str| crate::replies::About {
        project: "harbor".to_owned(),
        key: key.to_owned(),
    };
    open_home(&mut harness, 2);
    for key in [RECORD, "bookings: Can a boat book two berths?"] {
        // The session of the first is not there yet when the second is
        // answered.
        let about = about(key);
        harness.act(move |window, w, cx| window.open_decision(about, w, cx));
        harness.draw_meanwhile();
        harness.click_on("accept");
        read_and_start(&mut harness);
    }
    harness.wait_for_window("both have their answer", |window| {
        window.answers_given().len() == 2
    });
    wait_for_decisions(&mut harness, 1);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_long_request_is_read_before_it_is_sent() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let harbor = make(&mut harness, &HARBOR);
    let long = "It is served first when it rains, and last when it does not. ".repeat(30);
    let topic = format!(
        "# Bookings\n\n- Stage: development\n- Decide: Which quay comes first?\n  Recommended: \
         {long}\n\nWho comes.\n"
    );
    write_topic(&harbor, "bookings", &topic);
    amend_with_all(&harbor);
    look_again(&mut harness);
    wait_for_decisions(&mut harness, 1);
    harness.install_agent("claude");
    open_home(&mut harness, 1);
    harness.click_on("waits:decision:bookings: Which quay comes first?");
    harness.resize(1160., 1600.);
    harness.click_on("accept");
    for (width, height) in [(640., 420.), (1160., 720.)] {
        harness.resize(width, height);
        harness.draw();
        harness.draw();
        for part in ["request", "cancel", "create"] {
            let bounds = harness.act_for(|window| window.drawn.at(part));
            let bounds = bounds.expect("it is drawn");
            assert!(bounds.bottom() <= px(height), "{part} at {width}x{height}");
        }
    }
    show(&mut harness, "decide-long-start", WIDE_AND_NARROW);
    harness.resize(1160., 720.);
    harness.draw();
    let times = read_and_start(&mut harness);
    assert!(times >= 2, "it was started unread");
    harness.wait_for_window("it is started, and has the answer", |window| {
        window.answers_given().len() == 1
    });
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_not_looked_at_or_not_read_is_said() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    let top = make(&mut harness, &QUARRY);
    // All of them would be more than a message can hold.
    let mut text = format!("# {}\n\n- Stage: idea\n", "t".repeat(2000));
    let mut count = 0;
    while text.len() < 61_000 {
        text.push_str(&format!("- Decide: {count}\n"));
        count += 1;
    }
    text.push_str(&format!("\n{}\n", "p".repeat(2000)));
    write_topic(&top, "many", &text);
    amend_with_all(&top);
    look_again(&mut harness);
    wait_for_decisions(&mut harness, 20);
    assert!(harness.act_for(|window| window.disconnected().is_none()));
    let said = |harness: &mut Harness| {
        harness.act_for(|window| window.not_looked_at_in_words(Some("quarry")))
    };
    let left_out = said(&mut harness).expect("some are not told");
    let expected = format!("{} files or lines were not looked at", count - 20);
    assert!(left_out.starts_with(&expected), "{left_out}");

    // git cannot tell any more.
    std::fs::rename(top.join(".git"), top.join("not-git")).expect("it is moved");
    harness.cx.advance_clock(Duration::from_secs(61));
    harness.act(|window, w, cx| window.read_old_decisions(w, cx));
    harness.wait_for_window("it is said that it failed", |window| {
        let said = window.not_looked_at_in_words(Some("quarry"));
        said.is_some_and(|said| said.contains("What is to be decided in quarry could not be read"))
    });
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
    let yes = |harness: &mut Harness| {
        let kept = harness.cx.update(|cx| left::kept(cx)).replies;
        kept.values().any(|words| words == "yes")
    };
    while !yes(&mut harness) {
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
    let kept = harness.act_for(|window| window.words_kept());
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
    assert_eq!(harness.act_for(|window| window.words_kept()), ["yes"]);

    harness.click_on("accept");
    read_and_start(&mut harness);
    harness.wait_for_window("it is started, and has the answer", |window| {
        let mut tabs = window.sessions.iter();
        tabs.any(|tab| tab.worktree == "decide-0012") && window.answers_given().len() == 1
    });
    assert!(harness.act_for(|window| window.words_kept().is_empty()));
    wait_for_decisions(&mut harness, 2);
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

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_the_zoom_of_what_is_to_be_decided() {
    let mut harness = Harness::start("printf one; cat");
    start(&mut harness);
    make_both(&mut harness);
    wait_for_decisions(&mut harness, 3);
    open_home(&mut harness, 2);
    show_zoomed(&mut harness, "home");
    harness.click_on("waiting");
    show_zoomed(&mut harness, "decisions");
}
