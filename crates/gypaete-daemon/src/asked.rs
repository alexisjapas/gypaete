//! What the user asked in each session of a worktree, for the reviewer of
//! its work to know what was asked (ADR 0058).
//!
//! Each request is told by the hook of its agent as its turn starts. What
//! Gypaete writes there itself is left out, but for the request that a
//! handover carries, which is the task. Nothing else kept what the user
//! typed: these are kept beside the sessions, and go with the session.
//!
//! The thread that owns the state of the daemon keeps them, and the file is
//! written by a [`Keeper`].

use std::collections::BTreeMap;
use std::path::Path;

use gypaete_agents::review::Said;
use gypaete_proto::SessionId;
use serde_json::{Value, json};

use crate::files::Keeper;
use crate::records::{check_version, read_or_put_aside};

const FILE_NAME: &str = "asked.json";
const FILE_VERSION: u64 = 1;

/// The most that is kept for one session: the requests that came last, and
/// each one cut to so many characters. A reviewer is given less still.
const MOST_REQUESTS: usize = 200;
const LONGEST_REQUEST: usize = 16_000;

pub(crate) struct Asked {
    said: BTreeMap<SessionId, Vec<Said>>,
    file: Keeper,
}

impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked")
            .field("sessions", &self.said.len())
            .finish_non_exhaustive()
    }
}

impl Asked {
    /// Reads what is kept in `directory`, the one of the records of the
    /// sessions.
    pub(crate) fn open(directory: &Path) -> Self {
        let said = read_or_put_aside(directory, FILE_NAME, parse).unwrap_or_default();
        Self {
            said,
            file: Keeper::new(directory, FILE_NAME),
        }
    }

    /// Keeps what was asked in a session.
    pub(crate) fn keep(&mut self, session: &SessionId, text: &str, handover: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(LONGEST_REQUEST).collect();
        let said = self.said.entry(session.clone()).or_default();
        said.push(Said { text, handover });
        if said.len() > MOST_REQUESTS {
            said.remove(0);
        }
        self.write();
    }

    /// What was asked in a session, the oldest first.
    pub(crate) fn of(&self, session: &SessionId) -> Vec<Said> {
        self.said.get(session).cloned().unwrap_or_default()
    }

    /// Forgets a session: it is closed.
    pub(crate) fn forget(&mut self, session: &SessionId) {
        if self.said.remove(session).is_some() {
            self.write();
        }
    }

    fn write(&self) {
        self.file.write(render(&self.said));
    }
}

fn parse(text: &str) -> Result<BTreeMap<SessionId, Vec<Said>>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let sessions = value
        .get("sessions")
        .and_then(Value::as_object)
        .ok_or("it holds no sessions")?;
    Ok(sessions
        .iter()
        .map(|(id, said)| {
            let said = said
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|one| {
                    Some(Said {
                        text: one.get("text")?.as_str()?.to_owned(),
                        handover: one
                            .get("handover")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect();
            (SessionId::new(id.as_str()), said)
        })
        .collect())
}

fn render(said: &BTreeMap<SessionId, Vec<Said>>) -> String {
    let sessions: serde_json::Map<String, Value> = said
        .iter()
        .map(|(id, said)| {
            let said: Vec<Value> = said
                .iter()
                .map(|one| json!({ "text": one.text, "handover": one.handover }))
                .collect();
            (id.as_str().to_owned(), Value::Array(said))
        })
        .collect();
    let mut text = format!(
        "{:#}",
        json!({ "version": FILE_VERSION, "sessions": sessions })
    );
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench(std::path::PathBuf);

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn bench(name: &str) -> Bench {
        let directory =
            std::env::temp_dir().join(format!("gypaete-asked-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        Bench(directory)
    }

    #[test]
    fn what_was_asked_is_kept_until_its_session_is_forgotten() {
        let bench = bench("kept");
        let (seven, eight) = (SessionId::new("7"), SessionId::new("8"));
        {
            let mut asked = Asked::open(&bench.0);
            asked.keep(&seven, "  Make the wheel scroll. ", false);
            asked.keep(&seven, " \n", false);
            asked.keep(&seven, "And the touchpad.", true);
            asked.keep(&eight, "Something else.", false);
            asked.forget(&eight);
        }
        let asked = Asked::open(&bench.0);
        assert_eq!(
            asked.of(&seven),
            [
                Said {
                    text: "Make the wheel scroll.".to_owned(),
                    handover: false,
                },
                Said {
                    text: "And the touchpad.".to_owned(),
                    handover: true,
                },
            ]
        );
        assert_eq!(asked.of(&eight), []);
    }

    #[test]
    fn only_the_last_requests_are_kept_and_none_too_long() {
        let bench = bench("last");
        let mut asked = Asked::open(&bench.0);
        let seven = SessionId::new("7");
        for index in 0..=MOST_REQUESTS {
            asked.keep(&seven, &format!("request {index}"), false);
        }
        asked.keep(&seven, &"é".repeat(LONGEST_REQUEST + 5), false);
        let said = asked.of(&seven);
        assert_eq!(said.len(), MOST_REQUESTS);
        assert_eq!(said[0].text, "request 2");
        assert_eq!(
            said.last().expect("kept").text.chars().count(),
            LONGEST_REQUEST
        );
    }
}
