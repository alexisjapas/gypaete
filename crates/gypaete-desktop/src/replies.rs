//! What the user answers to the decisions that are written in the files of a
//! project: the lines of its topics, and the records that are still proposed.
//!
//! What they wrote, and what they chose and could not be given yet, is kept
//! by the window, as what they write for the questions of agents (ADR 0043):
//! it is let go of once the decision no longer waits.

use std::collections::HashMap;

use gypaete_client::{Decision, SessionId};
use gypaete_topics::record_number;
use serde_json::{Value, json};

/// Which decision: the project, by the name the window gives it, and what
/// tells it from the others there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct About {
    pub(crate) project: String,
    pub(crate) key: String,
}

impl About {
    pub(crate) fn new(project: &str, decision: &Decision) -> Self {
        Self {
            project: project.to_owned(),
            key: key(decision),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Accept,
    Refuse,
    /// What they wrote says it.
    Words,
}

impl Choice {
    const ALL: [(&str, Self); 3] = [
        ("accept", Self::Accept),
        ("refuse", Self::Refuse),
        ("words", Self::Words),
    ];
}

/// An answer that is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) choice: Choice,
    /// Whose agent it is for.
    pub(crate) to: SessionId,
    /// It has it. Until then it is kept: the agent is at work.
    pub(crate) given: bool,
    /// It ended its turn since: what it did with it can be seen.
    pub(crate) over: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reply {
    /// What the user wrote.
    pub(crate) words: String,
    /// `None` while they only write.
    pub(crate) sent: Option<Sent>,
}

pub(crate) type Replies = HashMap<About, Reply>;

/// The number of the record a document is, if it is one.
fn record(document: &str) -> Option<u32> {
    let file = document.strip_prefix(gypaete_topics::RECORDS)?;
    record_number(file.strip_prefix('/')?)
}

/// What tells a decision from the others of its project. A record is itself,
/// whoever asks about it.
pub(crate) fn key(decision: &Decision) -> String {
    match record(&decision.document) {
        Some(_) => decision.document.clone(),
        None => format!("{}: {}", decision.topic, decision.question),
    }
}

/// Whether a question of an agent, which goes with a document of this name,
/// is about the same record.
pub(crate) fn is_about(document: &str, decision: &Decision) -> bool {
    let file = decision.document.rsplit('/').next();
    record(&decision.document).is_some() && file == Some(document)
}

/// The record as one calls it, such as `ADR-0067`.
fn record_in_short(decision: &Decision) -> Option<String> {
    Some(format!("ADR-{:04}", record(&decision.document)?))
}

/// What is asked, in one line.
pub(crate) fn asked(decision: &Decision) -> String {
    if !decision.question.is_empty() {
        return decision.question.clone();
    }
    match decision.record_title.as_str() {
        "" => {
            let record = record_in_short(decision);
            format!("Accept {}?", record.as_deref().unwrap_or("this record"))
        }
        title => format!("Accept {title}?"),
    }
}

/// The same in a few words, for the card of a topic.
pub(crate) fn asked_in_short(decision: &Decision) -> String {
    record_in_short(decision).unwrap_or_else(|| decision.question.clone())
}

/// Whether there is something to accept: what is written in a document, or
/// what is recommended.
pub(crate) fn can_be_accepted(decision: &Decision) -> bool {
    record(&decision.document).is_some() || !decision.recommended.is_empty()
}

/// What the branch of an agent that is started for it is called.
pub(crate) fn branch(decision: &Decision) -> String {
    match record(&decision.document) {
        _ if !decision.topic.is_empty() => decision.topic.clone(),
        Some(number) => format!("decide-{number:04}"),
        None => "decide".to_owned(),
    }
}

/// What an agent is told of an answer: a line, as one types it, and what goes
/// with it.
pub(crate) fn message(decision: &Decision, choice: Choice, words: &str) -> (String, String) {
    let words = words.trim();
    let asked = asked(decision);
    let said = match choice {
        Choice::Accept => "I accept",
        Choice::Refuse => "I refuse",
        Choice::Words => "here is my answer",
    };
    let line = format!("You have my decision on \u{201c}{asked}\u{201d}: {said}.");
    let mut besides = Vec::new();
    if !words.is_empty() {
        besides.push(match choice {
            Choice::Words => format!("My answer:\n\n{words}"),
            _ => format!("I add:\n\n{words}"),
        });
    }
    if !decision.document.is_empty() {
        besides.push(format!("The document: {}", decision.document));
    }
    let mut write = Vec::new();
    if record(&decision.document).is_some() {
        write.push("say in the record what was decided, starting with its status".to_owned());
    }
    if !decision.topic.is_empty() {
        write.push(format!(
            "take the question out of .gypaete/topics/{0}.md, with `gypaete topic decide {0} \
             --undo`",
            decision.topic
        ));
    }
    besides.push(format!(
        "Write my answer down where it was asked: {}. Do it in the same commits as what follows \
         from it, and go on with that.",
        write.join(", and ")
    ));
    (line, besides.join("\n\n"))
}

/// What an agent that is started for an answer is asked.
pub(crate) fn request(decision: &Decision, choice: Choice, words: &str) -> String {
    let (line, besides) = message(decision, choice, words);
    format!("{line}\n\n{besides}")
}

pub(crate) fn to_json(replies: &Replies) -> Value {
    let mut replies: Vec<(&About, &Reply)> = replies.iter().collect();
    replies.sort_unstable_by_key(|(about, _)| *about);
    let replies = replies.into_iter().map(|(about, reply)| {
        let sent = reply.sent.as_ref().map(|sent| {
            let word = Choice::ALL.iter().find(|(_, it)| *it == sent.choice);
            json!({
                "choice": word.map(|(word, _)| word),
                "to": sent.to.to_string(),
                "given": sent.given,
            })
        });
        json!({
            "project": about.project,
            "decision": about.key,
            "words": reply.words,
            "sent": sent,
        })
    });
    replies.collect()
}

pub(crate) fn from_json(kept: &Value) -> Replies {
    let sent = |kept: &Value| {
        let word = kept["choice"].as_str()?;
        let choice = Choice::ALL.iter().find(|(known, _)| *known == word)?;
        Some(Sent {
            choice: choice.1,
            to: SessionId::new(kept["to"].as_str()?),
            given: kept["given"].as_bool().unwrap_or_default(),
            // Its turn may have ended while no window was there to see it.
            over: kept["given"].as_bool().unwrap_or_default(),
        })
    };
    let reply = |kept: &Value| {
        let about = About {
            project: kept["project"].as_str()?.to_owned(),
            key: kept["decision"].as_str()?.to_owned(),
        };
        let reply = Reply {
            words: kept["words"].as_str().unwrap_or_default().to_owned(),
            sent: sent(&kept["sent"]),
        };
        Some((about, reply))
    };
    let list = kept.as_array().map_or(&[][..], Vec::as_slice);
    list.iter().filter_map(reply).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposed() -> Decision {
        Decision {
            document: "docs/adr/0012-lights.md".to_owned(),
            record_title: "ADR-0012: Lights go out at midnight".to_owned(),
            ..Decision::default()
        }
    }

    fn written() -> Decision {
        Decision {
            topic: "berths".to_owned(),
            question: "Which quay comes first?".to_owned(),
            ..Decision::default()
        }
    }

    #[test]
    fn a_record_is_one_decision_whoever_asks() {
        let named = Decision {
            topic: "night".to_owned(),
            question: "Do lights go out?".to_owned(),
            ..proposed()
        };
        assert_eq!(key(&named), key(&proposed()));
        assert!(is_about("0012-lights.md", &named));
        assert!(!is_about("0013-lights.md", &named));
        assert_eq!(asked_in_short(&named), "ADR-0012");
        assert_eq!(asked(&named), "Do lights go out?");
        assert_eq!(
            asked(&proposed()),
            "Accept ADR-0012: Lights go out at midnight?"
        );
        // Another document can be that of several questions.
        let study = Decision {
            document: "docs/study.md".to_owned(),
            ..written()
        };
        assert!(!is_about("study.md", &study));
        assert_eq!(key(&study), key(&written()));
        assert!(!is_about("", &written()));
    }

    #[test]
    fn accept_is_offered_where_there_is_something_to_accept() {
        assert!(can_be_accepted(&proposed()));
        assert!(!can_be_accepted(&written()));
        let recommended = Decision {
            recommended: "The north one.".to_owned(),
            ..written()
        };
        assert!(can_be_accepted(&recommended));
    }

    #[test]
    fn an_agent_is_told_what_was_decided_and_where_to_write_it() {
        let (line, besides) = message(&proposed(), Choice::Accept, " ");
        assert_eq!(
            line,
            "You have my decision on \u{201c}Accept ADR-0012: Lights go out at \
             midnight?\u{201d}: I accept."
        );
        assert!(!line.contains('\n'));
        assert!(besides.contains("docs/adr/0012-lights.md"), "{besides}");
        assert!(besides.contains("its status"), "{besides}");
        assert!(!besides.contains("I add"), "{besides}");

        let request = request(
            &written(),
            Choice::Words,
            "The north one.\nThen the others.",
        );
        assert!(request.contains("here is my answer.\n\nMy answer:\n\nThe north one.\nThen"));
        assert!(request.contains("gypaete topic decide berths --undo"));
        assert_eq!(branch(&written()), "berths");
        assert_eq!(branch(&proposed()), "decide-0012");
    }

    #[test]
    fn what_is_written_is_read_again() {
        let about = |decision: &Decision| About::new("harbor", decision);
        let replies = Replies::from([
            (
                about(&proposed()),
                Reply {
                    words: "Not yet.".to_owned(),
                    sent: None,
                },
            ),
            (
                about(&written()),
                Reply {
                    words: String::new(),
                    sent: Some(Sent {
                        choice: Choice::Refuse,
                        to: SessionId::new("7"),
                        given: true,
                        over: true,
                    }),
                },
            ),
        ]);
        assert_eq!(from_json(&to_json(&replies)), replies);
        assert_eq!(from_json(&json!([{ "words": "x" }, 3])), Replies::new());
    }
}
