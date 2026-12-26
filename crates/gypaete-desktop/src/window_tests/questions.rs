//! What waits for the user, in the window.

use gypaete_client::{Ask, Document, Query, QueryAnswer, QuestionStep, Tell};

use super::gallery::{ALL, WIDE, WIDE_AND_NARROW, client, show, turn};
use super::*;
use crate::status::{About, Mark};
use crate::workspace::Side;

/// Shows the line Claude Code takes its requests on, always empty.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
stty raw -echo
rule='────────────────────────────────────────'
printf '\033]0;✳ Claude Code\007\033[?2004h'
printf '● It is asked, beside this terminal.\r\n\r\n%s\r\n❯ \r\n%s\033[4;3H' "$rule" "$rule"
exec cat >/dev/null
"#;

const CONTEXT: &str = "\
Today, **main** moves without a merge commit. Putting several branches together needs one for \
each: the history keeps a line for each task, and `git revert` takes one of them back.

### What it changes for you

- One click merges all that is ready, one after the other.
- If one fails, those before it stay merged.

The drawings are at https://example.org/drawings.
";

const DOCUMENT: &str = "\
# ADR-0043: What waits for the user is kept in one panel

- Status: Proposed
- Date: 2026-12-24

**In short.** An agent that needs a decision of the user runs `gypaete ask`, and ends its turn. \
An answer reaches it as a message, once it is at rest.

## Context

Agents ask in the text of their conversation. What one asked is found again only by going back \
to its terminal, and is gone with its worktree.

1. The panel lists what waits, by project.
2. The daemon writes it to disk before it says that it has it.

## Decision

**An agent asks with a command that returns at once.** It reads a text on its standard input:

```text
? One merge commit for each branch?
* Yes, only when several are merged together
- No, find another way
```

> Nothing leaves the list without an answer.
";

pub(super) fn merge_together() -> Ask {
    let query = |text: &str, why: &str, choices: [&str; 2]| Query {
        text: text.to_owned(),
        why: why.to_owned(),
        choices: choices.map(str::to_owned).to_vec(),
        recommended: Some(0),
    };
    Ask {
        title: "Merge together".to_owned(),
        context: CONTEXT.to_owned(),
        queries: vec![
            query(
                "One merge commit for each branch?",
                "It is what lets one task be taken back alone.",
                [
                    "Yes, only when several are merged together",
                    "No, find another way",
                ],
            ),
            query(
                "Does main move by itself when the tests pass?",
                "You have read each branch already.",
                [
                    "Yes, but not after a conflict was resolved",
                    "No, one last click each time",
                ],
            ),
        ],
        document: None,
        replaces: None,
    }
}

fn one_panel() -> Ask {
    Ask {
        title: "ADR-0043: what waits for you is kept in one panel".to_owned(),
        context: "Agents ask with a command, and you answer here.".to_owned(),
        queries: vec![Query {
            choices: vec!["Accept it".to_owned(), "Change it first".to_owned()],
            recommended: Some(0),
            ..Query::default()
        }],
        document: Some(Document {
            name: "0043-one-panel.md".to_owned(),
            text: DOCUMENT.to_owned(),
            ..Document::default()
        }),
        replaces: None,
    }
}

/// A repository `app` with a worktree for each name, an agent at rest in
/// each. The last one is shown.
pub(super) fn agents_in(harness: &mut Harness, names: &[&str]) -> Vec<SessionId> {
    harness.resize(1200., 760.);
    let programs = harness.connector.runtime_dir.path().join("agents");
    write_program(&programs.join("claude"), FAKE_CLAUDE);
    harness.act(|window, w, cx| window.list_agents(w, cx));
    harness.wait_for_window("the agent is found", |window| {
        let mut agents = window.agents.iter();
        agents.any(|agent| agent.name == "claude" && agent.installed)
    });
    add_a_repository(harness, "app");
    let program = harness
        .connector
        .runtime_dir
        .path()
        .join("agents")
        .join("claude");
    let program = program.to_string_lossy().into_owned();
    names
        .iter()
        .map(|name| {
            let create = CreateSession {
                worktree: Some(InWorktree {
                    repository: "app".to_owned(),
                    branch: (*name).to_owned(),
                    base: String::new(),
                }),
                ..session_to_create(std::slice::from_ref(&program))
            };
            harness.act(|window, w, cx| window.start(create, None, w, cx));
            let there = Place::new("app", name);
            harness.wait_for_window("the agent is there", move |window| {
                window.place == there && window.selected().is_some()
            });
            let session = harness.act_for(|window| window.selected().cloned().expect("a tab"));
            harness.report(&session, AgentEvent::new(AgentEventKind::Started));
            session
        })
        .collect()
}

pub(super) fn ask(harness: &mut Harness, session: &SessionId, ask: Ask) -> u64 {
    let id = client(harness).ask(session, ask).expect("it is asked");
    harness.wait_for_window("the question is known", |window| {
        let mut questions = window.known_questions().questions.iter();
        questions.any(|question| question.id == id)
    });
    id
}

fn step(window: &Workspace, id: u64) -> QuestionStep {
    let mut questions = window.known_questions().questions.iter();
    let question = questions.find(|question| question.id == id);
    question.expect("it is there").step.clone()
}

fn wait_for_step(harness: &mut Harness, id: u64, expected: &QuestionStep) {
    harness.wait_for_window(&format!("{expected:?}"), |window| {
        step(window, id) == *expected
    });
}

/// Clicks on a part of what is chosen, which is scrolled to it first.
fn reach(harness: &mut Harness, part: &str) {
    for _ in 0..60 {
        let page = harness.part("detail");
        let at = harness.middle_of_part(part);
        if at.y > page.top() && at.y < page.bottom() {
            harness.click_at(at);
            harness.draw();
            return;
        }
        let lines = if at.y < page.top() { 2. } else { -2. };
        harness.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: page.center(),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        harness.draw();
        harness.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: page.center(),
            delta: ScrollDelta::Lines(point(0., lines)),
            ..ScrollEvent::default()
        }));
    }
    harness.picture("out_of_reach");
    panic!("{part} is out of reach");
}

fn is_drawn(harness: &mut Harness, part: &str) -> bool {
    harness.draw();
    harness.act_for(|window| window.drawn.at(part).is_some())
}

fn held() -> QuestionStep {
    QuestionStep::Held("its agent is at work".to_owned())
}

/// Whether the panel shows a question, and which.
fn panel(harness: &mut Harness) -> Option<u64> {
    harness.draw();
    harness.act_for(Workspace::question_shown)
}

fn select(harness: &mut Harness, session: &SessionId) {
    let session = session.clone();
    harness.act(|window, w, cx| window.select(session, w, cx));
    harness.draw();
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_question_opens_in_front_of_its_terminal_and_is_answered_there() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["merge-together"]);
    let here = &agents[0];
    turn(&mut harness, here, None);
    // Nothing of the questions is there while none is asked.
    assert_eq!(harness.act_for(Workspace::side), None);
    assert!(!is_drawn(&mut harness, "question"));
    assert!(!is_drawn(&mut harness, "waiting"));
    let id = ask(&mut harness, here, merge_together());
    harness.wait_for_window("the panel opened", |window| {
        window.side() == Some(Side::Questions)
    });
    harness.act(|window, _, _| {
        assert_eq!(window.question_shown(), Some(id));
        // The terminal keeps the keys, and nothing else tells of it.
        assert!(!window.keys_are_for_side() && !window.is_covered());
        assert!(window.notices.is_empty(), "{:?}", window.notices);
    });
    harness.picture("question");

    // Not before each has its answer: a choice, or other words.
    reach(&mut harness, "choice:0:0");
    harness.click_on("send-answer");
    harness.draw();
    harness.act(|window, _, _| {
        assert_eq!(step(window, id), QuestionStep::Open);
        assert!(window.keys_are_for_side());
    });
    reach(&mut harness, "note:1");
    harness.press("n o t shift-enter y e t");
    harness.draw();
    let answers = [
        QueryAnswer {
            choice: Some(0),
            note: String::new(),
        },
        QueryAnswer {
            choice: None,
            note: "not\nyet".to_owned(),
        },
    ];
    assert_eq!(
        harness.act_for(|window| window.draft_of(id).cloned()),
        Some(answers.to_vec())
    );
    harness.press("ctrl-enter");
    wait_for_step(&mut harness, id, &held());
    // Nothing waits for the user there any more. The panel stays while the
    // answer can be taken back.
    let told = harness.act_for(|window| window.told_of(&Place::new("app", "merge-together")));
    assert_eq!(told, (Some(Mark::Working), Some("working".to_owned())));
    assert_eq!(panel(&mut harness), Some(id));
    harness.picture("question_sent");

    // Taken back, it is as it was sent, to be changed.
    harness.click_on("take-back");
    wait_for_step(&mut harness, id, &QuestionStep::Open);
    assert_eq!(harness.act_for(|window| window.draft_of(id).cloned()), None);
    reach(&mut harness, "choice:1:1");
    harness.click_on("send-answer");
    wait_for_step(&mut harness, id, &held());
    let sent = harness.act_for(|window| window.known_questions().questions[0].answers.clone());
    assert_eq!(sent[0], answers[0]);
    assert_eq!((sent[1].choice, &*sent[1].note), (Some(1), "not\nyet"));

    // Its agent is given it at the end of its turn, and is seen to begin:
    // the panel goes, and the terminal has the keys again.
    let ended = AgentEventKind::TurnEnded;
    harness.report(here, AgentEvent::new(ended).detail("It is asked."));
    wait_for_step(&mut harness, id, &QuestionStep::Written);
    assert!(is_drawn(&mut harness, "give-again"));
    harness.report(here, AgentEvent::new(AgentEventKind::TurnStarted));
    wait_for_step(&mut harness, id, &QuestionStep::Taken);
    harness.wait_for_window("the panel went", |window| window.side().is_none());
    assert!(!harness.act_for(Workspace::keys_are_for_side));
    assert!(!is_drawn(&mut harness, "waiting"));
    // It is under the pill, folded away with what was answered.
    harness.press("ctrl-shift-q");
    assert!(is_drawn(&mut harness, "overview"));
    assert!(!is_drawn(&mut harness, &format!("question:{id}")));
    harness.click_on("show-over");
    assert!(is_drawn(&mut harness, &format!("question:{id}")));
    harness.picture("question_over");
    // There, it can be read again.
    harness.click_on(&format!("question:{id}"));
    assert_eq!(panel(&mut harness), Some(id));
    assert!(!is_drawn(&mut harness, "overview"));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_window_says_whose_questions_it_shows() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["merge-together", "bones"]);
    select(&mut harness, &agents[0]);
    let shows = |harness: &mut Harness| {
        let mut shown = Vec::new();
        harness.act(|window, w, _| shown = window.shows_questions_of(w));
        agents
            .iter()
            .map(|id| shown.contains(id))
            .collect::<Vec<_>>()
    };
    // The panel would open for the one that is on the screen.
    assert_eq!(shows(&mut harness), [true, false]);
    // Over the changes, and without room, the gold button would be there.
    harness.click_on("changes");
    harness.draw();
    assert_eq!(shows(&mut harness), [true, false]);
    harness.click_on("changes");
    harness.resize(700., 600.);
    assert_eq!(shows(&mut harness), [true, false]);
    harness.resize(1200., 760.);
    // All that waits is listed under the pill.
    harness.press("ctrl-shift-q");
    harness.draw();
    assert_eq!(shows(&mut harness), [true, true]);
    harness.press("escape");
    harness.draw();
    assert_eq!(shows(&mut harness), [true, false]);
    // Nothing is seen behind a menu.
    harness.right_click_on("place:app/bones");
    harness.wait_for_window("a menu is open", |window| window.menu.is_some());
    assert_eq!(shows(&mut harness), [false, false]);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_question_is_seen_beside_its_agent_and_nowhere_else() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["merge-together", "bones"]);
    let id = ask(&mut harness, &agents[0], merge_together());
    harness.act(|window, _, _| {
        assert_eq!(window.side(), None);
        let notice = window.notices.pop().expect("the user is told");
        assert_eq!(notice.title, "claude in app › merge-together asks you");
        assert_eq!(notice.body, "Merge together");
        assert_eq!(notice.about, About::Session(agents[0].clone()));
    });
    // Its line says so, with the eye of what waits, and is one of those
    // that the window counts.
    let place = Place::new("app", "merge-together");
    harness.act(|window, _, _| {
        assert_eq!(
            window.told_of(&place),
            (
                Some(Mark::Waiting),
                Some("asks · Merge together, 2 questions".to_owned())
            )
        );
        assert_eq!(
            window.told_of(&Place::new("app", "bones")).0,
            Some(Mark::Idle)
        );
    });
    // The pill unfolds all that waits, and leads to it.
    harness.click_on("waiting");
    assert!(is_drawn(&mut harness, "overview"));
    harness.picture("question_elsewhere");
    harness.click_on("waiting");
    assert!(!is_drawn(&mut harness, "overview"));
    harness.click_on("asked:app");
    assert!(is_drawn(&mut harness, "overview"));
    harness.click_on(&format!("question:{id}"));
    harness.wait_for_window("its terminal and the question are shown", |window| {
        window.selected() == Some(&agents[0]) && window.question_shown() == Some(id)
    });
    assert!(!is_drawn(&mut harness, "overview"));

    // On another agent it is not there, and it is again on the way back.
    select(&mut harness, &agents[1]);
    assert_eq!(panel(&mut harness), None);
    select(&mut harness, &agents[0]);
    assert_eq!(panel(&mut harness), Some(id));

    // Closed, it waits behind its gold button, until the next visit.
    harness.press("ctrl-shift-q");
    assert_eq!(panel(&mut harness), None);
    assert!(is_drawn(&mut harness, "question"));
    harness.picture("question_closed");
    harness.click_on("question");
    assert_eq!(panel(&mut harness), Some(id));
    harness.click_on("close-side");
    assert_eq!(panel(&mut harness), None);
    select(&mut harness, &agents[1]);
    select(&mut harness, &agents[0]);
    assert_eq!(panel(&mut harness), Some(id));

    // Something new opens it again, without telling. Of two, the first is
    // shown, and the other is one step away.
    harness.press("ctrl-shift-q");
    let ask_there = |harness: &mut Harness, title: &str| {
        let asked = Ask {
            title: title.to_owned(),
            ..merge_together()
        };
        ask(harness, &agents[0], asked)
    };
    let another = ask_there(&mut harness, "Another");
    harness.act(|window, _, _| {
        assert!(window.notices.is_empty(), "{:?}", window.notices);
    });
    assert_eq!(panel(&mut harness), Some(id));
    harness.click_on("next-question");
    assert_eq!(panel(&mut harness), Some(another));
    harness.click_on("previous-question");
    assert_eq!(panel(&mut harness), Some(id));

    // The changes stay where they are, the question behind its button, and
    // they come back once it is closed.
    harness.click_on("changes");
    let more = ask_there(&mut harness, "One more");
    harness.act(|window, _, _| {
        assert_eq!(window.side(), Some(Side::Changes));
        assert!(window.notices.is_empty(), "{:?}", window.notices);
    });
    harness.click_on("question");
    assert_eq!(panel(&mut harness), Some(id));
    harness.press("ctrl-shift-q");
    assert_eq!(harness.act_for(Workspace::side), Some(Side::Changes));
    harness.click_on("changes");

    // The notification leads to the question.
    select(&mut harness, &agents[1]);
    let tag = format!("session-{}", agents[0]);
    harness.act(|window, w, cx| window.notification_clicked(&tag, w, cx));
    assert_eq!(panel(&mut harness), Some(more));

    // Where there is no room for both, a terminal is not covered for it.
    harness.press("ctrl-shift-q");
    harness.resize(700., 600.);
    ask_there(&mut harness, "The last one");
    assert_eq!(panel(&mut harness), None);
    // Asked for, it has all the room, and the keys, and leaves it to the
    // terminal again.
    harness.click_on("question");
    harness.draw();
    assert!(harness.act_for(|window| window.is_covered() && window.keys_are_for_side()));
    harness.click_on("show-its-terminal");
    assert_eq!(panel(&mut harness), None);
    // With room again, it is beside the terminal.
    select(&mut harness, &agents[1]);
    select(&mut harness, &agents[0]);
    harness.resize(1200., 760.);
    harness.draw();
    assert_eq!(panel(&mut harness), Some(id));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_chosen_and_not_sent_is_there_in_the_next_window() {
    let mut harness = Harness::start("printf one; cat");
    let file = harness.connector.runtime_dir.path().join("window.json");
    harness.cx.update(|cx| left::install(file.clone(), cx));
    let agents = agents_in(&mut harness, &["merge-together", "bones"]);
    let id = ask(&mut harness, &agents[1], merge_together());
    harness.wait_for_window("the panel opened", |window| window.side().is_some());
    reach(&mut harness, "choice:0:1");
    reach(&mut harness, "note:0");
    harness.press("w h y");
    harness.draw();
    let draft = harness.act_for(|window| window.draft_of(id).cloned().expect("a draft"));
    // It stays when another agent is looked at.
    select(&mut harness, &agents[0]);
    select(&mut harness, &agents[1]);
    assert_eq!(panel(&mut harness), Some(id));
    assert_eq!(
        harness.act_for(|window| window.draft_of(id).cloned()),
        Some(draft.clone())
    );
    let deadline = Instant::now() + TIMEOUT;
    while harness.cx.update(|cx| left::kept(cx)).answers.get(&id) != Some(&draft) {
        assert!(Instant::now() < deadline, "nothing was written");
        harness.cx.advance_clock(Duration::from_millis(600));
        harness.draw();
    }
    // Neither the window nor the daemon is the one it was.
    harness.stop_daemon();
    harness.start_daemon();
    harness.reopen_window();
    harness.resize(1200., 760.);
    harness.wait_for_window("the question is known", |window| {
        window.known_questions().questions.len() == 1
    });
    select(&mut harness, &agents[1]);
    assert_eq!(panel(&mut harness), Some(id));
    assert_eq!(
        harness.act_for(|window| window.draft_of(id).cloned()),
        Some(draft)
    );
    harness.picture("question_kept");
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_question_outlives_its_session_and_its_answer_goes_elsewhere() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["merge-together", "bones"]);
    let id = ask(&mut harness, &agents[0], one_panel());
    let other = ask(&mut harness, &agents[0], merge_together());
    // What asks before it closes says what is left open.
    let close = Action::CloseSession(agents[0].clone());
    harness.act(|window, w, cx| window.choose(close, w, cx));
    harness.draw();
    harness.picture("question_left_open");
    harness.click_on("agree");
    let gone = agents[0].clone();
    harness.wait_for_window("it is closed", move |window| {
        window.sessions.iter().all(|known| known.id != gone)
    });
    // It waits under the pill, and opens beside what is shown.
    harness.click_on("waiting");
    harness.click_on(&format!("question:{id}"));
    assert_eq!(panel(&mut harness), Some(id));

    // The document is read as it was.
    reach(&mut harness, "read-document");
    harness.wait_for_window("it is there", Workspace::is_document_read);
    harness.draw();
    harness.picture("question_document");
    harness.click_on("back-to-question");
    reach(&mut harness, "choice:0:0");
    harness.click_on("give-answer");
    harness.wait_for_window("the agents are offered", |window| window.menu.is_some());
    let offered = harness.act_for(|window| {
        let menu = window.menu.as_ref().expect("a menu");
        menu.actions.clone()
    });
    let [offered] = &offered[..] else {
        panic!("one other agent is there: {offered:?}");
    };
    assert_eq!(offered.label(), "bones · Claude Code");
    harness.picture("question_given_elsewhere");
    let give = offered.clone();
    harness.act(|window, w, cx| window.choose(give, w, cx));
    // It is at rest: it is given it at once.
    wait_for_step(&mut harness, id, &QuestionStep::Written);

    // Or the user passes it on.
    harness.click_on("waiting");
    harness.click_on(&format!("question:{other}"));
    reach(&mut harness, "choice:0:0");
    reach(&mut harness, "choice:1:0");
    harness.click_on("copy-answer");
    wait_for_step(&mut harness, other, &QuestionStep::ByHand);
    let copied = harness.clipboard().expect("it is copied");
    assert!(
        copied.starts_with("Merge together\n\n1. One merge"),
        "{copied}"
    );
    assert!(copied.contains("\nAnswer: Yes, but not after"), "{copied}");
    // Over, it is not in the way any more.
    assert_eq!(panel(&mut harness), None);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn points_are_added_and_ticked_and_questions_put_away() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["merge-together"]);
    // With nothing that waits, Ctrl+Shift+Q unfolds the list all the same.
    harness.press("ctrl-shift-q");
    harness.click_on("add-point");
    harness.press("t r y space i t enter");
    harness.wait_for_window("it is written down", |window| {
        window.known_questions().follow_ups.len() == 1
    });
    let point = harness.act_for(|window| window.known_questions().follow_ups[0].clone());
    assert_eq!((&*point.text, &*point.repository), ("try it", "app"));
    assert!(!is_drawn(&mut harness, "new-point"));
    // A point to follow keeps a pill, without gold.
    assert!(is_drawn(&mut harness, "waiting"));
    harness.click_on(&format!("tick:{}", point.id));
    harness.wait_for_window("it is done", |window| {
        window.known_questions().follow_ups[0]
            .done_unix_ms
            .is_some()
    });
    assert!(!is_drawn(&mut harness, &format!("point:{}", point.id)));
    assert!(!is_drawn(&mut harness, "waiting"));

    let id = ask(&mut harness, &agents[0], merge_together());
    let row = format!("question:{id}");
    harness.right_click_on(&row);
    harness.act(|window, w, cx| {
        let menu = window.menu.as_ref().expect("its menu is open");
        assert_eq!(menu.actions, [Action::PutAway(id)]);
        window.choose(Action::PutAway(id), w, cx);
    });
    wait_for_step(&mut harness, id, &QuestionStep::PutAway);
    assert!(!is_drawn(&mut harness, "asked:app"));
    assert_eq!(panel(&mut harness), None);
    harness.click_on("show-over");
    harness.click_on(&row);
    harness.click_on("bring-back");
    wait_for_step(&mut harness, id, &QuestionStep::Open);
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_tour_of_what_waits_for_the_user() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let agents = agents_in(
        &mut harness,
        &["order-worktrees", "bones", "merge-together"],
    );
    harness.press("ctrl-shift-q");
    show(&mut harness, "questions-none", WIDE);
    harness.press("escape");
    let first = ask(&mut harness, &agents[2], merge_together());
    let accept = ask(&mut harness, &agents[1], one_panel());
    let place = Ask {
        title: "Where a new worktree goes in the list".to_owned(),
        ..one_panel()
    };
    ask(
        &mut harness,
        &agents[0],
        Ask {
            document: None,
            ..place
        },
    );
    let client = client(&harness);
    for point in [
        "Try the icon: does the window come to the front?",
        "Push main to origin",
    ] {
        client.follow(None, "app", point).expect("it is noted");
    }
    client
        .follow(
            Some(agents[0].clone()),
            "",
            "The native view of GPUI: what is said on Saturday",
        )
        .expect("it is noted");
    harness.wait_for_window("the points are known", |window| {
        window.known_questions().follow_ups.len() == 3
    });
    // The panel is not over the terminal of a narrow window by itself.
    show(&mut harness, "questions", ALL);
    harness.click_on("waiting");
    show(&mut harness, "questions-overview", WIDE_AND_NARROW);
    harness.press("escape");
    reach(&mut harness, "choice:0:0");
    reach(&mut harness, "choice:1:1");
    reach(&mut harness, "note:1");
    harness.press("n o t space y e t");
    show(&mut harness, "questions-answered", WIDE);
    harness.press("ctrl-shift-f");
    show(&mut harness, "questions-whole", WIDE);
    harness.press("ctrl-shift-f");
    turn(&mut harness, &agents[2], None);
    harness.click_on("send-answer");
    wait_for_step(&mut harness, first, &held());
    show(&mut harness, "questions-sent", WIDE);
    harness.press("ctrl-shift-q");
    show(&mut harness, "questions-closed", WIDE);
    select(&mut harness, &agents[1]);
    assert_eq!(panel(&mut harness), Some(accept));
    show(&mut harness, "questions-to-accept", WIDE);
    reach(&mut harness, "read-document");
    harness.wait_for_window("it is there", Workspace::is_document_read);
    show(&mut harness, "questions-document", WIDE);
    harness.click_on("back-to-question");
    harness.click_on("waiting");
    harness.click_on("add-point");
    harness.press("a space p o i n t");
    show(&mut harness, "questions-adding", WIDE);
}

/// The list, as the owner chose it on drawings: one eye for all that waits
/// for them, a check for what was said to be ready, a dot for a turn that is
/// over.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_list_tells_who_asks_from_who_is_ready_and_from_a_turn_that_is_over() {
    let mut harness = Harness::start(r"printf '\033]0;~\007$ \r\n'; cat");
    let names = [
        "at-work",
        "blocked",
        "asks",
        "asks-ready",
        "asks-at-work",
        "ready",
        "over",
    ];
    let agents = agents_in(&mut harness, &names);
    let client = client(&harness);
    let turn_over = |harness: &mut Harness, session: &SessionId, words: &str| {
        harness.report(session, AgentEvent::new(AgentEventKind::TurnStarted));
        harness.report(
            session,
            AgentEvent::new(AgentEventKind::TurnEnded).detail(words),
        );
    };
    harness.report(&agents[0], AgentEvent::new(AgentEventKind::TurnStarted));
    harness.report(&agents[1], AgentEvent::new(AgentEventKind::TurnStarted));
    let blocked = AgentEvent::new(AgentEventKind::Blocked).detail("Bash: cargo test");
    harness.report(&agents[1], blocked);
    for at in [2, 3, 5, 6] {
        turn_over(
            &mut harness,
            &agents[at],
            "The wheel scrolls, the speed is to be seen.",
        );
    }
    harness.report(&agents[4], AgentEvent::new(AgentEventKind::TurnStarted));
    // What is ready is said here without a review (ADR 0058).
    client.set_review("app", false).expect("turned off");
    for at in [3, 5] {
        let cwd = harness.act_for(|window| {
            window
                .sessions
                .iter()
                .find(|known| known.id == agents[at])
                .expect("it")
                .cwd
                .clone()
        });
        let path = std::path::PathBuf::from(&cwd);
        std::fs::write(path.join("work"), names[at]).expect("write a file");
        git(&path, &["add", "work"]);
        git(&path, &["commit", "--quiet", "--message", "work"]);
        let session = Some(agents[at].clone());
        client
            .mark_ready(&cwd, "the tabs have a color", session)
            .expect("it is ready");
    }
    ask(&mut harness, &agents[2], merge_together());
    ask(&mut harness, &agents[3], one_panel());
    ask(&mut harness, &agents[4], merge_together());
    ask(&mut harness, &agents[4], one_panel());
    harness.press("ctrl-shift-t");
    let expected = [
        (Mark::Working, "working"),
        (Mark::Waiting, "waiting · Bash: cargo test"),
        (Mark::Waiting, "asks · Merge together, 2 questions"),
        (
            Mark::Waiting,
            "ready, but waits for your answer · ADR-0043: what waits for you is kept in one \
             panel",
        ),
        (Mark::Waiting, "working, asks · Merge together, and 1 more"),
        // It wrote the same file as asks-ready, in other words. That one
        // waits for an answer, so that this one goes first.
        (
            Mark::Done,
            "in the way of asks-ready · the tabs have a color",
        ),
        (
            Mark::Over,
            "turn over · The wheel scrolls, the speed is to be seen.",
        ),
    ];
    for (name, (mark, words)) in names.into_iter().zip(expected) {
        let place = Place::new("app", name);
        harness.wait_for_window(&format!("{name}: {words}"), |window| {
            window.told_of(&place) == (Some(mark), Some(words.to_owned()))
        });
    }
    // What is ready can be reviewed while it asks.
    assert!(is_drawn(&mut harness, "end:place:app/asks-ready"));
    show(&mut harness, "list-who-asks", WIDE_AND_NARROW);
    harness.act(|window, _, cx| window.toggle_list(cx));
    show(&mut harness, "list-who-asks-folded", WIDE);
}

const SHEET: &str = "\
The first build takes most of its time in the dependencies, which are compiled once.

| Part | First time | Again |
|:-----|-----------:|------:|
| Dependencies | 6 min | — |
| **Our crates** | 1 min 40 | 12 s |

- `cargo build` keeps what did not change.
- The window tests need a graphics adapter.

```sh
cargo test --workspace -- --ignored
```
";

fn tell(harness: &mut Harness, session: &SessionId, title: &str) -> u64 {
    let told = Tell {
        title: title.to_owned(),
        text: SHEET.to_owned(),
    };
    let id = client(harness).tell(session, told).expect("it is told");
    harness.wait_for_window("the sheet is known", |window| {
        let mut sheets = window.known_questions().sheets.iter();
        sheets.any(|sheet| sheet.id == id)
    });
    id
}

/// The sheet on the side, if there is one.
fn sheet(harness: &mut Harness) -> Option<u64> {
    harness.draw();
    harness.act_for(Workspace::sheet_on_side)
}

fn is_seen(window: &Workspace, id: u64) -> bool {
    let mut sheets = window.known_questions().sheets.iter();
    sheets.any(|sheet| sheet.id == id && sheet.seen_unix_ms.is_some())
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_sheet_is_read_beside_its_agent_and_waits_for_nothing() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["bones", "fix-tabs"]);
    let here = &agents[1];
    assert!(!is_drawn(&mut harness, "sheet"));
    let id = tell(&mut harness, here, "Why the first build is slow");
    // It opens beside the terminal, which keeps the keys, and nothing
    // waits: no pill, no notice.
    harness.wait_for_window("the sheet opened", |window| {
        window.side() == Some(Side::Sheet)
    });
    harness.act(|window, _, _| {
        assert_eq!(window.sheet_on_side(), Some(id));
        assert!(!window.keys_are_for_side() && !window.is_covered());
        assert!(window.notices.is_empty(), "{:?}", window.notices);
    });
    assert!(!is_drawn(&mut harness, "waiting"));
    // Once on the screen, it is seen.
    harness.wait_for_window("it is seen", move |window| is_seen(window, id));
    assert!(is_drawn(&mut harness, "sheet"));
    assert!(!is_drawn(&mut harness, "new-sheet"));
    harness.picture("sheet");

    // Its words are selected with the mouse, and copied.
    let page = harness.part("sheet-text");
    let from = point(page.left() + px(24.), page.top() + px(70.));
    harness.press_button_at(from);
    harness.draw();
    harness.drag_to(point(page.left() + px(160.), page.top() + px(150.)));
    harness.release_button_at(point(page.left() + px(160.), page.top() + px(150.)));
    harness.draw();
    let selected = harness.act_for(Workspace::sheet_selection);
    let selected = selected.expect("something is selected");
    assert!(selected.contains("dependencies"), "{selected:?}");
    assert!(harness.act_for(Workspace::keys_are_for_side));
    harness.picture("sheet_selected");
    harness.press("ctrl-c");
    assert_eq!(harness.clipboard(), Some(selected));
    // The button copies all of it, as it was written.
    harness.click_on("copy-side");
    assert_eq!(harness.clipboard().as_deref(), Some(SHEET.trim_end()));

    // Closed, it is behind "Sheet", and does not open by itself again.
    harness.click_on("close-side");
    assert_eq!(sheet(&mut harness), None);
    select(&mut harness, &agents[0]);
    assert!(!is_drawn(&mut harness, "sheet"));
    select(&mut harness, here);
    assert_eq!(sheet(&mut harness), None);
    harness.click_on("sheet");
    assert_eq!(sheet(&mut harness), Some(id));
    harness.click_on("sheet");
    assert_eq!(sheet(&mut harness), None);

    // A new one opens, and the one before is a step away. Told again under
    // its title, a sheet takes the place of the one before.
    let other = tell(&mut harness, here, "Where the time goes");
    assert_eq!(sheet(&mut harness), Some(other));
    harness.click_on("previous-sheet");
    assert_eq!(sheet(&mut harness), Some(id));
    let again = tell(&mut harness, here, "Why the first build is slow");
    assert_eq!(sheet(&mut harness), Some(again));
    harness.act(|window, _, _| assert_eq!(window.known_questions().sheets.len(), 2));

    // A question comes first, and the sheet is back once it is closed.
    let question = ask(&mut harness, here, merge_together());
    assert_eq!(panel(&mut harness), Some(question));
    harness.press("ctrl-shift-q");
    assert_eq!(sheet(&mut harness), Some(again));
    // Opened by the user, the sheet is over it, which waits behind its gold
    // button.
    harness.click_on("question");
    assert_eq!(panel(&mut harness), Some(question));
    harness.click_on("sheet");
    assert_eq!(sheet(&mut harness), Some(again));
    assert!(is_drawn(&mut harness, "question"));
    harness.click_on("close-side");

    // The changes stay, and what is new waits behind "Sheet", with a dot.
    harness.click_on("changes");
    let last = tell(&mut harness, here, "The last word");
    harness.draw();
    assert_eq!(harness.act_for(Workspace::side), Some(Side::Changes));
    assert!(is_drawn(&mut harness, "new-sheet"));
    harness.picture("sheet_behind_the_changes");
    harness.click_on("sheet");
    assert_eq!(sheet(&mut harness), Some(last));
    harness.wait_for_window("it is seen", move |window| is_seen(window, last));
    harness.click_on("close-side");
    assert_eq!(harness.act_for(Workspace::side), Some(Side::Changes));
    harness.click_on("changes");

    // Its session closed, it is found under the pill.
    let close = Action::CloseSession(here.clone());
    harness.act(|window, w, cx| window.choose(close, w, cx));
    harness.draw();
    harness.click_on("agree");
    let gone = here.clone();
    harness.wait_for_window("it is closed", move |window| {
        window.sessions.iter().all(|known| known.id != gone)
    });
    harness.click_on("waiting");
    harness.click_on("show-sheets");
    harness.picture("sheet_left");
    harness.click_on(&format!("sheet:{last}"));
    assert_eq!(sheet(&mut harness), Some(last));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_its_agent_no_longer_asks_goes_and_says_so() {
    let mut harness = Harness::start("printf one; cat");
    let agents = agents_in(&mut harness, &["two-computers"]);
    let here = &agents[0];
    turn(&mut harness, here, None);
    let first = ask(&mut harness, here, merge_together());
    harness.wait_for_window("it is shown", |window| {
        window.question_shown() == Some(first)
    });
    reach(&mut harness, "choice:0:0");
    let draft = harness.act_for(|window| window.draft_of(first).cloned());
    assert!(draft.is_some());

    // Replaced, the panel goes to what replaces it, which starts empty and
    // says what it replaces. What was begun stays with the one before.
    let instead = Ask {
        replaces: Some(first),
        ..one_panel()
    };
    let second = ask(&mut harness, here, instead);
    wait_for_step(&mut harness, first, &QuestionStep::Replaced(second));
    assert_eq!(panel(&mut harness), Some(second));
    assert!(is_drawn(&mut harness, "replaces"));
    assert_eq!(
        harness.act_for(|window| window.draft_of(second).cloned()),
        None
    );
    assert_eq!(
        harness.act_for(|window| window.draft_of(first).cloned()),
        draft
    );
    harness.picture("question_replaces");
    harness.click_on("read-replaced");
    assert_eq!(panel(&mut harness), Some(first));
    assert!(is_drawn(&mut harness, "show-replacing"));
    harness.click_on("show-replacing");
    assert_eq!(panel(&mut harness), Some(second));

    // Its document changed in the turn of its agent: the card says so.
    let path = harness.connector.runtime_dir.path().join("0054.md");
    std::fs::write(&path, "# Before\n").expect("write");
    let with_file = Ask {
        document: Some(Document {
            name: "0054.md".to_owned(),
            text: "# Before\n".to_owned(),
            path: path.to_string_lossy().into_owned(),
        }),
        ..merge_together()
    };
    let third = ask(&mut harness, here, with_file);
    std::fs::write(&path, "# After\n").expect("write");
    harness.report(here, AgentEvent::new(AgentEventKind::TurnEnded));
    harness.wait_for_window("it is marked", |window| {
        let mut questions = window.known_questions().questions.iter();
        questions.any(|question| question.id == third && question.document_changed)
    });

    // Taken back while it is being answered: the panel goes on to what is
    // left, and a line says what went.
    select(&mut harness, here);
    harness.act(|window, w, cx| window.show_question(second, w, cx));
    assert_eq!(panel(&mut harness), Some(second));
    reach(&mut harness, "choice:0:0");
    let session = here.clone();
    client(&harness)
        .withdraw_question(&session, second, "You said more since.")
        .expect("it is taken back");
    let withdrawn = QuestionStep::Withdrawn("You said more since.".to_owned());
    wait_for_step(&mut harness, second, &withdrawn);
    assert_eq!(panel(&mut harness), Some(third));
    assert!(is_drawn(&mut harness, "question-gone"));
    assert!(is_drawn(&mut harness, "document-changed"));
    harness.picture("question_gone");
    harness.click_on("show-gone");
    assert_eq!(panel(&mut harness), Some(second));
    assert!(!is_drawn(&mut harness, "question-gone"));
    // What was chosen is still there to be read.
    assert!(
        harness
            .act_for(|window| window.draft_of(second).cloned())
            .is_some()
    );
}
