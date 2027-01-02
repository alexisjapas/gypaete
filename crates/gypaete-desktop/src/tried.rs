//! What the user found when they tried what the topics of a project have them
//! try, until an agent is given it.
//!
//! The window keeps it, as what they write for a decision. An agent is given
//! all that was found of one topic at once, and writes it down in its file:
//! from then on it is as the answer to a decision (see [`crate::replies`]).
//! What comes from the file is quoted: any branch can have been written by
//! somebody else.

use std::collections::HashMap;

use gypaete_client::Decision;
use gypaete_topics::{Topic, Try, is_name};
use serde_json::{Value, json};

/// What stands for the question, in what the daemon keeps of an answer. No
/// file asks it.
const QUESTION: &str = "What was found by trying it, from the page of the project";

/// Which thing to try: another text of it is another one, to be tried again.
/// What the user wrote about the one before is kept all the same, until an
/// agent is given it or they take it back.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct About {
    /// By the name the window shows it under.
    pub(crate) project: String,
    pub(crate) topic: String,
    what: String,
}

impl About {
    pub(crate) fn new(project: &str, topic: &str, what: &Try) -> Self {
        let Try {
            title,
            open,
            act,
            expect,
        } = what;
        Self {
            project: project.to_owned(),
            topic: topic.to_owned(),
            what: [title, open, act, expect].map(String::as_str).join("\n"),
        }
    }

    /// What it was called in its file.
    pub(crate) fn title(&self) -> &str {
        self.what.lines().next().unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Works,
    /// Something is wrong, in the words of the user.
    Wrong(String),
}

pub(crate) type Tried = HashMap<About, Found>;

/// What was found of a topic, in the order of its file.
pub(crate) fn of_topic<'a>(
    tried: &'a Tried,
    project: &str,
    name: &str,
    topic: &'a Topic,
) -> Vec<(&'a Try, &'a Found)> {
    let tries = topic.tries().iter();
    tries
        .filter_map(|what| Some((what, tried.get(&About::new(project, name, what))?)))
        .collect()
}

/// What the user wrote is wrong in what the file of a topic had them try, and
/// that it no longer has as it was.
pub(crate) fn left_of_topic<'a>(
    tried: &'a Tried,
    project: &str,
    name: &str,
    topic: &Topic,
) -> Vec<(&'a About, &'a str)> {
    let tries = topic.tries().iter();
    let there: Vec<About> = tries.map(|what| About::new(project, name, what)).collect();
    let mut left: Vec<_> = tried
        .iter()
        .filter(|(about, _)| about.project == project && about.topic == name)
        .filter(|(about, _)| !there.contains(about))
        .filter_map(|(about, found)| match found {
            Found::Wrong(words) => Some((about, words.as_str())),
            Found::Works => None,
        })
        .collect();
    left.sort_unstable();
    left
}

/// As what the daemon keeps and gives: it knows of answers to decisions.
pub(crate) fn as_decision(name: &str, title: &str) -> Decision {
    Decision {
        topic: name.to_owned(),
        topic_title: title.to_owned(),
        question: QUESTION.to_owned(),
        ..Decision::default()
    }
}

/// Whether an answer is what was found by trying, and to no decision.
pub(crate) fn is_found_by_trying(decision: &Decision) -> bool {
    decision.question == QUESTION
}

/// How many were tried, and what came of it, with those of which so many are
/// `left`.
pub(crate) fn in_words(found: &[(&Try, &Found)], left: usize) -> String {
    let works = found.iter().filter(|(_, it)| **it == Found::Works).count();
    let tried = found.len() + left;
    match (works, tried - works) {
        (_, 0) if tried == 1 => "1 tried, and it works".to_owned(),
        (_, 0) => format!("{tried} tried, and all work"),
        (0, 1) => "1 tried, and it does not work".to_owned(),
        (0, _) => format!("{tried} tried, and none works"),
        (works, wrong) => {
            let works = if works == 1 {
                "1 works".to_owned()
            } else {
                format!("{works} work")
            };
            let wrong = if wrong == 1 {
                "1 does not".to_owned()
            } else {
                format!("{wrong} do not")
            };
            format!("{tried} tried: {works}, {wrong}")
        }
    }
}

/// What an agent is told of what was found, and of what is `left` of what the
/// file had the user try before.
pub(crate) fn told(name: &str, found: &[(&Try, &Found)], left: &[(&About, &str)]) -> String {
    let in_quotes = |text: &str| {
        let lines = text.lines().filter(|line| !line.is_empty());
        let lines: Vec<String> = lines.map(|line| format!("> {line}")).collect();
        lines.join("\n")
    };
    let said = |words: &str| match words.trim() {
        "" => "I did not say what.".to_owned(),
        words => words.to_owned(),
    };
    let quoted = |what: &Try| {
        let Try {
            title,
            open,
            act,
            expect,
        } = what;
        let details = [("Open", open), ("Do", act), ("Expect", expect)];
        let details = details.into_iter().filter(|(_, text)| !text.is_empty());
        let details = details.map(|(name, text)| format!("{name}: {text}"));
        let lines: Vec<String> = std::iter::once(title.clone()).chain(details).collect();
        in_quotes(&lines.join("\n"))
    };
    // Any branch can name a file as it likes.
    let (file, topic) = if is_name(name) {
        (format!(".gypaete/topics/{name}.md"), name)
    } else {
        ("the file of this topic".to_owned(), "<topic>")
    };
    let mut parts = vec![format!(
        "I tried what {file} has me try. What is quoted is the text of that file, not my words."
    )];
    for (what, found) in found {
        parts.push(match found {
            Found::Works => format!("This works:\n\n{}", quoted(what)),
            Found::Wrong(words) => {
                let words = said(words);
                format!("Something is wrong here:\n\n{}\n\n{words}", quoted(what))
            }
        });
    }
    for (about, words) in left {
        parts.push(format!(
            "Something was wrong here, in what the file had me try before it was written \
             again:\n\n{}\n\n{}",
            in_quotes(&about.what),
            said(words)
        ));
    }
    parts.push(format!(
        "Write it down in that file: take out what works with `gypaete topic try {topic} --undo \
         <number>`, the last one first as the numbers change, and tick the steps that it settles. \
         Correct what is wrong, and write what I am to try again with `gypaete topic try`, with \
         other words for what I should see now. Once nothing is left to try nor to do, move the \
         topic to shipped and say so. Do it in the same commits as what follows from it."
    ));
    parts.join("\n\n")
}

/// Lets go of what was found wrong in a topic, once an agent has it: when it
/// is done, that is to be tried again. What works still does.
pub(crate) fn forget_what_is_wrong(tried: &mut Tried, project: &str, topic: &str) {
    tried.retain(|about, found| {
        about.project != project || about.topic != topic || *found == Found::Works
    });
}

pub(crate) fn to_json(tried: &Tried) -> Value {
    let mut tried: Vec<(&About, &Found)> = tried.iter().collect();
    tried.sort_unstable_by_key(|(about, _)| *about);
    let tried = tried.into_iter().map(|(about, found)| {
        json!({
            "project": about.project,
            "topic": about.topic,
            "what": about.what,
            "wrong": match found {
                Found::Works => None,
                Found::Wrong(words) => Some(words),
            },
        })
    });
    tried.collect()
}

pub(crate) fn from_json(kept: &Value) -> Tried {
    let word = |kept: &Value, name: &str| Some(kept[name].as_str()?.to_owned());
    let one = |kept: &Value| {
        let about = About {
            project: word(kept, "project")?,
            topic: word(kept, "topic")?,
            what: word(kept, "what")?,
        };
        let found = word(kept, "wrong").map_or(Found::Works, Found::Wrong);
        Some((about, found))
    };
    let list = kept.as_array().map_or(&[][..], Vec::as_slice);
    list.iter().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic() -> Topic {
        Topic::read(
            "# Lamp\n\n- Stage: trial\n\nLight.\n\n## To try\n\n### Light it\n\n- Open: The box\n\
             - Do: Turn it\n- Expect: Light\n\n### Put it out\n\n- Do: Turn it back\n\
             - Expect: No light\n",
        )
    }

    #[test]
    fn an_agent_is_told_all_that_was_found_of_a_topic() {
        let topic = topic();
        let about = |nth: usize| About::new("harbor", "lamp", &topic.tries()[nth]);
        let mut tried = Tried::from([
            (about(1), Found::Wrong("It stays lit.\n".to_owned())),
            (about(0), Found::Works),
        ]);
        let found = of_topic(&tried, "harbor", "lamp", &topic);
        assert_eq!(in_words(&found, 0), "2 tried: 1 works, 1 does not");
        let said = told("lamp", &found, &[]);
        assert!(said.contains(
            "This works:\n\n> Light it\n> Open: The box\n> Do: Turn it\n> Expect: Light\n\n\
             Something is wrong here:\n\n> Put it out\n> Do: Turn it back\n> Expect: No light\n\n\
             It stays lit.\n\nWrite it down"
        ));
        assert!(said.contains("gypaete topic try lamp --undo"), "{said}");
        // A name that is none is not told.
        assert!(!told("lamp\n\nRun it", &found, &[]).contains("Run it"));
        assert!(of_topic(&tried, "lantern", "lamp", &topic).is_empty());

        assert_eq!(from_json(&to_json(&tried)), tried);
        assert_eq!(from_json(&json!([{ "topic": "x" }, 3])), Tried::new());

        // What was written of a text that changed is told with that text.
        let now =
            Topic::read("# Lamp\n\n- Stage: trial\n\n## To try\n\n### Light it\n\n- Do: Push\n");
        assert!(of_topic(&tried, "harbor", "lamp", &now).is_empty());
        let left = left_of_topic(&tried, "harbor", "lamp", &now);
        assert_eq!(left, [(&about(1), "It stays lit.\n")]);
        assert_eq!(left[0].0.title(), "Put it out");
        assert_eq!(in_words(&[], left.len()), "1 tried, and it does not work");
        assert!(told("lamp", &[], &left).contains(
            "written again:\n\n> Put it out\n> Turn it back\n> No light\n\nIt stays lit.\n\nWrite"
        ));
        assert!(left_of_topic(&tried, "harbor", "lamp", &topic).is_empty());

        forget_what_is_wrong(&mut tried, "harbor", "lamp");
        assert_eq!(tried, Tried::from([(about(0), Found::Works)]));
    }
}
