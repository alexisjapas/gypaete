//! The conversation with the agent of the main working tree, beside the page
//! of its project.

use gypaete_client::{Proposal, SessionId};

use super::super::gallery::{ALL, client};
use super::super::project::{is_drawn, open_the_page};
use super::super::topics::{wait_for_topics, write_all_topics, write_topic};
use super::*;
use crate::left;
use crate::workspace::Spot;

impl Harness {
    /// The page of a project with topics, whose main working tree has nobody,
    /// with an agent that says what `files` have.
    fn on_a_page(files: &[(&str, Vec<Value>)]) -> (Self, std::path::PathBuf) {
        let mut harness = Self::on_a_conversation(files);
        let kept = harness.connector.runtime_dir.path().join("window.json");
        harness.cx.update(|cx| left::install(kept, cx));
        let app = add_a_repository(&mut harness, "app");
        write_all_topics(&app);
        open_the_page(&mut harness, "app");
        wait_for_topics(&mut harness, "roadmap");
        let program = harness.connector.runtime_dir.path().join("agents/claude");
        let program = program.to_string_lossy().into_owned();
        harness.act(move |window, _, cx| {
            for agent in &mut window.agents {
                if agent.name == "claude" {
                    agent.program.clone_from(&program);
                }
            }
            cx.notify();
        });
        (harness, app)
    }

    fn write_on_the_page(&mut self, keys: &'static str) {
        self.wait_for_part("write-to-main");
        self.click_on("write-to-main");
        self.press(keys);
        self.draw();
    }

    fn main_agent(&mut self) -> SessionId {
        self.wait_for_window("an agent is in the main working tree", |window| {
            window.main_agent().is_some()
        });
        let found = self.act_for(|window| window.main_agent().map(|tab| tab.id.clone()));
        found.expect("it is there")
    }

    fn spot(&mut self) -> Option<Spot> {
        self.draw();
        self.act_for(|window| window.conversation_spot())
    }
}

/// It writes a topic as it is asked to, and says so.
fn adds_a_topic() -> Vec<Value> {
    let new = json!({"command": "gypaete topic new --name tides 'Tides by the hour'",
        "description": "Write the topic"});
    let mut turn = vec![
        uses("t1", "Bash", &new),
        gave("t1", ".gypaete/topics/tides.md", &json!({})),
    ];
    turn.extend(says(
        "I wrote it down as an idea, and propose an agent for it.",
    ));
    turn.push(ends());
    turn
}

const TIDES: &str = "# Tides by the hour\n\n- Kind: feature\n- Stage: idea\n- Theme: Look\n\n\
                     The height of the sea for each hour of the day.\n";

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_is_written_on_the_page_starts_the_agent_that_leads_it() {
    let (mut harness, app) = Harness::on_a_page(&[("turn-1", adds_a_topic())]);
    assert_eq!(harness.spot(), Some(Spot::Beside));
    show(&mut harness, "lead-nobody", ALL);

    // The arrows are for the topics until the box is clicked.
    let before = harness.act_for(|window| window.topic_shown());
    harness.press("right");
    harness.draw();
    let after = harness.act_for(|window| window.topic_shown());
    assert_ne!(before, after);
    harness.write_on_the_page("T i d e s left right");
    assert_eq!(after, harness.act_for(|window| window.topic_shown()));
    write_topic(&app, "tides", TIDES);
    harness.press("enter");

    // Nobody said that the files there can be trusted: it is asked there.
    harness.wait_for_part("trust");
    assert!(harness.act_for(|window| window.project_shown().is_some()));
    show(&mut harness, "lead-trust", WIDE_AND_NARROW);
    harness.click_on("trust");
    let agent = harness.main_agent();
    harness.wait_for_part("write");

    // What it did to the topics is on the page at once, and is looked at.
    harness.wait_for_window("the new topic is looked at", |window| {
        window.topic_shown().as_deref() == Some("tides")
    });
    let told = harness.told("told");
    assert_eq!(told[0]["message"]["content"], "Tides");
    assert!(harness.act_for(|window| window.project_shown().is_some()));

    // What it proposes is over its box.
    let proposal = Proposal {
        name: "tides".to_owned(),
        summary: "Tides by the hour".to_owned(),
        message: "Work on the topic tides.".to_owned(),
        agent: "claude".to_owned(),
        model: "opus".to_owned(),
        effort: "medium".to_owned(),
        ..Proposal::default()
    };
    client(&harness)
        .propose(&agent, proposal)
        .expect("it is proposed");
    harness.wait_for_part("start-proposal");
    let (card, write) = (harness.part("start-proposal"), harness.part("write"));
    assert!(card.bottom() <= write.top());
    show(&mut harness, "lead", ALL);

    // What is being written goes from the page to the tab, and back.
    harness.press("A n d");
    harness.click_on("open-main-tab");
    let wanted = agent.clone();
    harness.wait_for_window("its tab is shown", move |window| {
        window.project_shown().is_none() && window.selected() == Some(&wanted)
    });
    assert_eq!(harness.written(), "And");
    harness.press("space t h e n");
    open_the_page(&mut harness, "app");
    harness.wait_for_part("conversation-block");
    assert_eq!(harness.written(), "And then");

    // Escape gives the keys back to the page, and then closes it.
    harness.click_on("talk");
    harness.press("escape");
    assert!(harness.act_for(|window| window.project_shown().is_some()));
    harness.press("escape");
    harness.wait_for_window("the page is closed", |window| {
        window.project_shown().is_none()
    });
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn the_conversation_of_the_page_is_put_away_and_is_a_line_when_narrow() {
    let mut turn = says("The **roadmap** is next: nothing is missing before it.").to_vec();
    turn.push(ends());
    let (mut harness, _) = Harness::on_a_page(&[("turn-1", turn)]);

    // Its edge is dragged, and it is as wide as that in the next window.
    let edge = harness.middle_of_part("conversation-edge");
    let before = harness.part("conversation-beside").size.width;
    harness.press_button_at(edge);
    harness.drag_to(edge - point(px(20.), px(0.)));
    harness.drag_to(edge - point(px(60.), px(0.)));
    harness.release_button_at(edge - point(px(60.), px(0.)));
    let wider = harness.part("conversation-beside").size.width;
    assert!(wider > before, "{wider} after {before}");

    // Put away, a button brings it back.
    harness.click_on("close-side");
    assert_eq!(harness.spot(), Some(Spot::Away));
    assert!(!is_drawn(&mut harness, "conversation-block"));
    show(&mut harness, "lead-away", WIDE);
    harness.click_on("conversation-button");
    assert_eq!(harness.spot(), Some(Spot::Beside));

    // A narrow window has a line of it, which opens in the place of the page.
    harness.resize(600., 640.);
    assert_eq!(harness.spot(), Some(Spot::Line));
    assert!(is_drawn(&mut harness, "project-page"));
    harness.write_on_the_page("N e x t enter");
    harness.wait_for_part("trust");
    assert_eq!(harness.spot(), Some(Spot::Whole));
    harness.click_on("trust");
    harness.main_agent();
    harness.wait_for_part("write");
    harness.wait_at_rest_on_the_page();
    harness.click_on("fold-conversation");
    assert!(is_drawn(&mut harness, "project-page"));
    assert!(is_drawn(&mut harness, "write"));
    // Written in the line, it is there once it is opened.
    harness.click_on("write");
    harness.press("M o r e");
    show(&mut harness, "lead-line", WIDE_AND_NARROW);
    harness.resize(600., 640.);
    harness.click_on("unfold-conversation");
    assert_eq!(harness.spot(), Some(Spot::Whole));
    let talk = harness.act_for(|window| window.talked_to().cloned());
    assert!(talk.is_some());
    harness.press("escape");
    assert_eq!(harness.spot(), Some(Spot::Line));
    assert!(harness.act_for(|window| window.project_shown().is_some()));

    // From the line to its tab, it is whole there.
    assert!(!is_drawn(&mut harness, "talk"));
    let agent = harness.main_agent();
    harness.click_on(&format!("tab:{agent}"));
    harness.wait_for_part("talk");
    assert_eq!(harness.written(), "More");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn an_agent_of_main_in_its_terminal_is_brought_to_the_page() {
    let (mut harness, app) = Harness::on_a_page(&[]);
    let program = harness.connector.runtime_dir.path().join("agents/claude");
    let create = gypaete_client::CreateSession {
        cwd: app.to_string_lossy().into_owned(),
        ..session_to_create(&[program.to_string_lossy().into_owned()])
    };
    client(&harness).create_session(create).expect("it starts");
    harness.main_agent();
    harness.wait_for_part("talk-here");
    show(&mut harness, "lead-terminal", WIDE);
    harness.click_on("talk-here");
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    assert!(harness.act_for(|window| window.project_shown().is_some()));
    assert!(harness.act_for(|window| window.main_agent().is_some_and(|tab| tab.conversation)));
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn who_refuses_to_trust_the_files_can_be_asked_again() {
    let (mut harness, app) = Harness::on_a_page(&[]);
    let program = harness.connector.runtime_dir.path().join("agents/claude");
    let create = gypaete_client::CreateSession {
        cwd: app.to_string_lossy().into_owned(),
        ..session_to_create(&[program.to_string_lossy().into_owned()])
    };
    client(&harness).create_session(create).expect("it starts");
    harness.main_agent();
    for _ in 0..2 {
        harness.wait_for_part("talk-here");
        harness.click_on("talk-here");
        harness.wait_for_part("in-its-terminal");
        harness.click_on("in-its-terminal");
    }
    harness.wait_for_part("talk-here");
    assert!(harness.act_for(|window| window.main_agent().is_some_and(|tab| !tab.conversation)));
    // No terminal is there to type in: the keys are for the page.
    let before = harness.act_for(|window| window.topic_shown());
    harness.press("right");
    harness.draw();
    assert_ne!(before, harness.act_for(|window| window.topic_shown()));
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn escape_leaves_the_box_of_the_page_and_stops_nothing() {
    let run = json!({"command": "npm test", "description": "Run the tests"});
    let mut turn = vec![uses("t1", "Bash", &run)];
    turn.extend(begins("While the tests run: nothing is wrong so"));
    let (mut harness, _) = Harness::on_a_page(&[("turn-1", turn)]);
    harness.write_on_the_page("G o enter");
    harness.wait_for_part("trust");
    harness.click_on("trust");
    let agent = harness.main_agent();
    harness.wait_for_part("stop");
    let agents = harness.connector.runtime_dir.path().join("agents");
    let interrupted = agents.join("said/interrupted");

    // A list is put away first, and then the keys are for the page.
    harness.click_on("write");
    harness.press("/");
    harness.wait_for_part("command:compact");
    harness.press("escape");
    harness.wait_without("command:compact");
    harness.press("backspace escape");
    let before = harness.act_for(|window| window.topic_shown());
    harness.press("right");
    harness.draw();
    assert_ne!(before, harness.act_for(|window| window.topic_shown()));
    std::thread::sleep(Duration::from_millis(200));
    harness.wait_for_part("stop");
    assert!(!interrupted.exists(), "the button does it");

    // In its tab there is no page to go back to: Escape stops it.
    harness.click_on(&format!("tab:{agent}"));
    harness.wait_for_part("talk");
    harness.click_on("write");
    harness.press("escape");
    harness.wait_without("stop");
    assert!(interrupted.exists());
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn a_picture_pasted_in_the_line_is_seen_there() {
    let (mut harness, _) = Harness::on_a_page(&[("turn-1", vec![ends()])]);
    harness.resize(600., 640.);
    harness.write_on_the_page("G o enter");
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.main_agent();
    harness.wait_for_part("write");
    harness.click_on("fold-conversation");
    assert_eq!(harness.spot(), Some(Spot::Line));
    let paste = |harness: &mut Harness| {
        harness.cx.update(|cx| {
            let png = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3]);
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(&png));
        });
        harness.click_on("write");
        harness.press("ctrl-v");
        harness.wait_for_part("picture:0");
    };
    paste(&mut harness);
    show(&mut harness, "lead-line-picture", WIDE_AND_NARROW);
    harness.resize(600., 640.);
    harness.click_on("picture:0");
    harness.wait_without("picture:0");
    paste(&mut harness);
    harness.click_on("send");
    harness.wait_without("picture:0");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn the_first_message_of_a_page_is_dictated_as_any_other() {
    let (mut harness, _) = Harness::on_a_page(&[("turn-1", vec![ends()])]);
    harness.has_a_voice(Some("small"), "un or tri");
    harness.wait_for_part("write-to-main");
    harness.wait_for_part("dictate");
    show(&mut harness, "lead-nobody-dictate", WIDE);
    // So can it be from the line of a narrow window.
    harness.resize(600., 640.);
    assert_eq!(harness.spot(), Some(Spot::Line));
    harness.click_on("dictate");
    harness.wait_for_part("dictation");
    show(&mut harness, "lead-line-dictating", WIDE_AND_NARROW);
    harness.resize(600., 640.);
    harness.press("enter");
    harness.wait_without("dictation");
    harness.press("enter");
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.main_agent();
    harness.wait_for_part("write");
    harness.wait_at_rest_on_the_page();
    let told = harness.told("told");
    assert_eq!(
        told[0]["message"]["content"],
        "un or tri\n\n(Dictated: some words may have been misheard.)"
    );
    harness.click_on("fold-conversation");
    assert_eq!(harness.spot(), Some(Spot::Line));
    harness.wait_for_part("dictate");
}

impl Harness {
    fn wait_at_rest_on_the_page(&mut self) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let mut rows = None;
            self.act(|window, _, cx| {
                let talk = window.main_talk(cx);
                rows = talk.and_then(|talk| talk.read(cx).at_rest());
            });
            if rows.is_some_and(|rows| rows > 1) {
                return;
            }
            assert!(Instant::now() < deadline, "never at rest");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
