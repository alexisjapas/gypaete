//! Dictating (ADR 0069), with a script in the place of `gypaete-voice`: no
//! test opens a microphone.

use super::gallery::{WIDE, WIDE_AND_NARROW, show};
use super::*;
use serde_json::Value;

/// Hears a voice as soon as it listens, and writes what `said` has next to
/// it. Its models are the files of a directory.
const VOICE: &str = r#"#!/bin/sh
here=${0%/*}/voice
mkdir -p "$here"
echo "$*" >> "$here/runs"
case $1 in
list)
  has() { [ -e "$here/$1" ] && echo true || echo false; }
  echo '{"models": [
    {"name": "large", "title": "Large", "best_for": "The fewest wrong words.",
     "needs": "No graphics card.", "bytes": 1404711296, "memory_mb": 1500, "here": '$(has large)'},
    {"name": "small", "title": "Small", "best_for": "The fastest and the lightest.",
     "needs": "No graphics card.", "bytes": 334728224, "memory_mb": 450, "here": '$(has small)'}]}';;
fetch)
  echo '{"there": 140000000}'
  while [ ! -e "$here/go" ]; do sleep 0.01; done
  touch "$here/$2";;
remove) rm "$here/$2";;
learn) cat >> "$here/learned";;
corrections)
  if [ -e "$here/forgotten" ]; then echo '{"corrections": []}'
  else echo '{"corrections": [["or tri", "worktree"], ["mine", "main"]]}'; fi;;
forget) echo "$2" >> "$here/forgotten";;
serve)
  echo '{"ready": true}'
  while read -r what number; do case $what in
    listen)
      echo "{\"listening\": $number}"
      for loud in 0.02 0.1 0.3 0.2 0.05 0.25 0.4 0.3 0.1 0.2 0.35 0.15 0.05 0.2; do
        echo "{\"loud\": $loud, \"of\": $number}"
      done;;
    write)
      echo "write $number" >> "$here/told"
      echo "{\"writing\": $number}"
      while [ -e "$here/slow" ]; do sleep 0.01; done
      echo "{\"wrote\": \"$(cat "$here/said")\", \"of\": $number}";;
    forget) echo "forget $number" >> "$here/told";;
  esac; done;;
esac
"#;

impl Harness {
    /// A file of the program that hears.
    fn of_the_voice(&self, name: &str) -> std::path::PathBuf {
        let agents = self.connector.runtime_dir.path().join("agents");
        agents.join("voice").join(name)
    }

    pub(super) fn has_a_voice(&mut self, chosen: Option<&'static str>, said: &str) {
        write_program(&self.connector.voice_program.clone(), VOICE);
        std::fs::create_dir_all(self.of_the_voice("")).expect("create it");
        std::fs::write(self.of_the_voice("said"), said).expect("write it");
        self.act(move |_, _, cx| {
            settings::change(
                |settings| settings.dictation = chosen.map(str::to_owned),
                cx,
            );
        });
    }

    fn wait_for_told(&mut self, told: &str) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.draw();
            let now = std::fs::read_to_string(self.of_the_voice("told")).unwrap_or_default();
            if now == told {
                return;
            }
            assert!(Instant::now() < deadline, "it was told {now:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_is_said_is_written_in_the_terminal_and_not_sent() {
    let script = "printf 'ready '; read -r line; echo \"[$line]\"; exec cat";
    let mut harness = Harness::start(script);
    harness.has_a_voice(Some("small"), r"Renomme\nle worktree.");
    harness.wait_until("the program", |screen| screen.text().contains("ready"));
    harness.press("ctrl-shift-space");
    harness.wait_for_part("dictation");
    show(&mut harness, "voice-terminal", WIDE);
    harness.press("enter");
    harness.wait_until("what was said", |screen| {
        screen.text().contains("ready Renomme le worktree.")
    });
    harness.wait_without("dictation");
    let sent = harness.screen().text().contains('[');
    assert!(!sent, "the user sends it");
    harness.press("enter");
    harness.wait_until("what was sent", |screen| {
        screen.text().contains("[Renomme le worktree.")
    });

    // The key again ends it as well, and Escape forgets it.
    harness.press("ctrl-shift-space ctrl-shift-space");
    harness.wait_for_told("write 1\nwrite 2\n");
    harness.wait_without("dictation");
    harness.press("ctrl-shift-space");
    harness.wait_for_part("dictation");
    harness.press("escape");
    harness.wait_without("dictation");
    harness.wait_for_told("write 1\nwrite 2\nforget 3\n");

    // Held while one speaks, it is enough to let go of it.
    let keystroke = Keystroke::parse("ctrl-shift-space").expect("a key");
    for is_held in [false, true, true] {
        harness.dispatch(PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held,
            prefer_character_input: false,
        }));
    }
    harness.wait_for_part("dictation");
    std::thread::sleep(Duration::from_millis(450));
    let let_go = gpui::KeyUpEvent { keystroke };
    harness.dispatch(PlatformInput::KeyUp(let_go));
    harness.wait_for_told("write 1\nwrite 2\nforget 3\nwrite 4\n");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_is_said_is_written_in_the_box_it_was_said_in() {
    let mut harness = Harness::on_a_conversation(&[]);
    harness.has_a_voice(Some("small"), "la crate du daemon");
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    harness.press("R e g a r d e");
    harness.click_on("dictate");
    harness.wait_for_part("dictation");
    show(&mut harness, "voice-box", WIDE_AND_NARROW);

    // An Enter too early does not send the rest without it.
    std::fs::write(harness.of_the_voice("slow"), "").expect("have it be slow");
    harness.press("enter");
    harness.wait_for_told("write 1\n");
    show(&mut harness, "voice-writing", WIDE);
    harness.press("enter");
    std::fs::remove_file(harness.of_the_voice("slow")).expect("go on");
    harness.wait_without("dictation");
    assert_eq!(harness.written(), "Regarde la crate du daemon");
    assert!(harness.told("told").is_empty(), "the user sends it");

    // The microphone does not stay open when the user goes elsewhere.
    harness.press("ctrl-shift-space");
    harness.wait_for_part("dictation");
    harness.act(|window, w, cx| window.open_settings(w, cx));
    harness.wait_for_told("write 1\nwrite 2\n");
    let talk = harness.talk();
    let deadline = Instant::now() + TIMEOUT;
    while harness.cx.update(|cx| talk.read(cx).written(cx))
        != "Regarde la crate du daemon la crate du daemon"
    {
        assert!(Instant::now() < deadline, "what was said is lost");
        harness.draw();
    }
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn a_model_is_downloaded_chosen_and_removed_in_the_settings() {
    let mut harness = Harness::start("exec cat");
    harness.has_a_voice(None, "");
    // Low enough for the models to be under what is seen first.
    harness.resize(900., 420.);
    harness.wait_until("the program", |_| true);
    let chosen = |harness: &mut Harness| harness.cx.update(|cx| settings::current(cx).dictation);

    // Without a model, the key shows where one is chosen.
    harness.press("ctrl-shift-space");
    harness.wait_for_part("voice:small");
    for _ in 0..3 {
        harness.draw();
    }
    let at = harness.part("voice:large");
    assert!(at.bottom() < px(420.), "it is out of sight: {at:?}");
    show(&mut harness, "voice-settings", WIDE_AND_NARROW);
    harness.click_on("voice:large");
    harness.draw();
    harness.act(|window, _, _| assert!(window.in_settings));
    show(&mut harness, "voice-download", WIDE);
    assert_eq!(chosen(&mut harness), None, "it is not there yet");
    std::fs::write(harness.of_the_voice("go"), "").expect("let it end");
    let deadline = Instant::now() + TIMEOUT;
    while chosen(&mut harness).as_deref() != Some("large") {
        assert!(Instant::now() < deadline, "never downloaded");
        harness.draw();
    }
    harness.wait_for_window("the list", |window| window.has_voice_model("large"));
    show(&mut harness, "voice-chosen", WIDE);

    harness.resize(1160., 720.);
    // The one that is chosen is given up by the same click.
    harness.click_on("voice:large");
    assert_eq!(chosen(&mut harness), None);
    harness.click_on("voice:large");
    assert_eq!(chosen(&mut harness).as_deref(), Some("large"));
    harness.click_on("voice-language:any");
    let language = harness
        .cx
        .update(|cx| settings::current(cx).dictation_language);
    assert_eq!(language.as_deref(), Some("any"));

    harness.act(|window, w, cx| {
        let (name, title) = ("large".to_owned(), "Large".to_owned());
        window.choose(Action::RemoveVoice { name, title }, w, cx);
    });
    harness.draw();
    assert!(harness.of_the_voice("large").exists(), "it is asked first");
    harness.press("enter");
    harness.wait_for_window("the list", |window| !window.has_voice_model("large"));
    assert_eq!(chosen(&mut harness), None);
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_cannot_be_dictated_is_said() {
    let mut harness = Harness::start("exec cat");
    harness.has_a_voice(Some("small"), "");
    harness.wait_until("the program", |_| true);
    let program = harness.connector.voice_program.clone();
    write_program(
        &program,
        "#!/bin/sh\necho 'gypaete voice: no memory' >&2; exit 1",
    );
    harness.press("ctrl-shift-space");
    harness.wait_for_window("why", |window| {
        matches!(&window.said, Some(Said::Refusal { why, .. }) if why.contains("no memory")
            || why.contains("is gone"))
    });
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn a_dictated_message_says_so_and_a_corrected_one_is_learned_from() {
    let mut harness = Harness::on_a_conversation(&[]);
    harness.has_a_voice(Some("small"), "un or tri");
    harness.start_the_conversation();
    harness.wait_for_part("trust");
    harness.click_on("trust");
    harness.wait_for_part("write");
    let dictate = |harness: &mut Harness| {
        harness.click_on("dictate");
        harness.wait_for_part("dictation");
        harness.press("enter");
        harness.wait_without("dictation");
        assert_eq!(harness.written(), "un or tri");
    };
    let sent = |harness: &mut Harness, text: &str| {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let told = harness.told("told");
            if told.iter().any(|told| told.to_string().contains(text)) {
                return told;
            }
            assert!(Instant::now() < deadline, "it was told {told:?}");
            harness.draw();
        }
    };
    dictate(&mut harness);
    harness.press("enter");
    sent(&mut harness, r"un or tri\n\n(Dictated: some words may have");
    assert!(!harness.of_the_voice("learned").exists(), "nothing changed");

    dictate(&mut harness);
    for _ in 0.."or tri".len() {
        harness.press("backspace");
    }
    harness.press("w o r k t r e e enter");
    let told = sent(&mut harness, "un worktree");
    let corrected = told.iter().map(Value::to_string);
    let mut corrected = corrected.filter(|told| told.contains("un worktree"));
    assert!(corrected.all(|told| !told.contains("Dictated")));
    let deadline = Instant::now() + TIMEOUT;
    let learned = loop {
        let text = std::fs::read_to_string(harness.of_the_voice("learned")).unwrap_or_default();
        if let Ok(learned) = serde_json::from_str::<Value>(&text) {
            break learned;
        }
        assert!(Instant::now() < deadline, "nothing was learned");
        harness.draw();
    };
    assert_eq!(learned["wrote"], "un or tri");
    assert_eq!(learned["sent"], "un worktree");
    assert!(learned["directory"].is_string(), "{learned}");

    // Erased, it is as if it had not been dictated.
    dictate(&mut harness);
    for _ in 0.."un or tri".len() {
        harness.press("backspace");
    }
    harness.press("c o m m i t enter");
    let told = sent(&mut harness, "commit");
    let mut typed = told.iter().map(Value::to_string);
    assert!(typed.all(|told| !told.contains("commit") || !told.contains("Dictated")));
    std::thread::sleep(Duration::from_millis(200));
    let text = std::fs::read_to_string(harness.of_the_voice("learned")).expect("learned");
    assert_eq!(text.matches("wrote").count(), 1, "{text}");
}

#[test]
#[ignore = "needs a GPU and fonts"]
fn what_is_corrected_is_shown_in_the_settings_and_forgotten() {
    let mut harness = Harness::start("exec cat");
    harness.has_a_voice(None, "");
    harness.resize(1160., 900.);
    harness.wait_until("the program", |_| true);
    // Without a model, the key brings this part of the settings into sight.
    harness.press("ctrl-shift-space");
    harness.wait_for_part("voice-correction:or tri");
    for _ in 0..3 {
        harness.draw();
    }
    show(&mut harness, "voice-corrections", WIDE_AND_NARROW);
    let forgotten = |harness: &Harness| {
        std::fs::read_to_string(harness.of_the_voice("forgotten")).unwrap_or_default()
    };
    harness.act(|window, w, cx| window.choose(Action::ForgetCorrection(None), w, cx));
    harness.draw();
    assert_eq!(forgotten(&harness), "", "it is asked first");
    harness.press("escape");
    harness.act(|window, w, cx| {
        let one = Action::ForgetCorrection(Some("or tri".to_owned()));
        window.choose(one, w, cx);
    });
    harness.wait_without("voice-correction:or tri");
    assert_eq!(forgotten(&harness), "or tri\n");
    harness.act(|window, w, cx| window.choose(Action::ForgetCorrection(None), w, cx));
    harness.draw();
    harness.press("enter");
    let deadline = Instant::now() + TIMEOUT;
    while forgotten(&harness) != "or tri\n--all\n" {
        assert!(Instant::now() < deadline, "not forgotten");
        harness.draw();
    }
}
