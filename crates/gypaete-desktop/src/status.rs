//! What the window says of the status of a session: in the list, and to a
//! user who is looking elsewhere.

use gypaete_client::{SessionId, SessionInfo, Status};

/// How much a state asks for the user's attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Nothing to do, nothing going on.
    Quiet,
    /// At work: leave it alone.
    Busy,
    /// Cannot go on without the user.
    Attention,
    /// Finished: there is something to look at.
    Finished,
}

/// What a row of the list says of a session besides its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Badge {
    pub(crate) tone: Tone,
    /// The state in a word or two, then what the agent said with it.
    pub(crate) text: String,
}

/// What a row of the list says of a session that is stopped.
pub(crate) const STOPPED: &str = "stopped";

/// The badge of a session; `None` for a plain program that runs.
pub(crate) fn badge(session: &SessionInfo) -> Option<Badge> {
    // Nothing runs in it: whatever else is said of it is from before.
    if session.stopped {
        return Some(Badge {
            tone: Tone::Quiet,
            text: STOPPED.to_owned(),
        });
    }
    if let Some(exit) = session.exit {
        return Some(Badge {
            tone: Tone::Quiet,
            text: match exit.code {
                Some(code) => format!("exited {code}"),
                None => "exited".to_owned(),
            },
        });
    }
    let tone = match session.status {
        Status::None => return None,
        Status::Idle => Tone::Quiet,
        Status::Working => Tone::Busy,
        Status::Waiting => Tone::Attention,
        Status::Done => Tone::Finished,
    };
    let mut text = session.status.as_str().to_owned();
    if !session.status_detail.is_empty() {
        text.push_str(" · ");
        text.push_str(&session.status_detail);
    }
    Some(Badge { tone, text })
}

/// What a row of the list says of a session whose host is another build of
/// Gypaete than the daemon.
pub(crate) const ANOTHER_HOST: &str = "host of another build";

/// Whether a row of the list says that the session is kept by a host of
/// another build than the daemon: what was changed in the host since the
/// session was started is not in it, and only a new session has it. Not
/// said of a session whose program has ended, which has nothing left to
/// gain from another host.
pub(crate) fn has_another_host(session: &SessionInfo) -> bool {
    session.exit.is_none() && session.host_is_another_build
}

/// What is said of a session when it is asked whether to close it: the
/// state it is in, then what closing it does.
pub(crate) fn before_closing(session: &SessionInfo) -> &'static str {
    if session.stopped {
        // Nothing is ended: what goes is what was kept to start it again.
        return "It is stopped. Closing it forgets it, with what its terminal showed.";
    }
    if session.exit.is_some() {
        return "Its program has ended. Closing the session ends it.";
    }
    match session.status {
        Status::Working => "It is still working. Closing the session ends it.",
        Status::Waiting => "It is waiting for you. Closing the session ends it.",
        Status::None | Status::Idle | Status::Done => {
            "Its program still runs. Closing the session ends it."
        }
    }
}

/// What is shown in the place of the terminal of a stopped session, until
/// the session is started again.
pub(crate) fn when_stopped(session: &SessionInfo) -> String {
    format!(
        "{} is stopped. Enter, or a click on it, starts it again.",
        name(session)
    )
}

/// Something worth telling a user who is not looking at the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) session: SessionId,
    pub(crate) title: String,
    pub(crate) body: String,
}

impl Notice {
    /// Identifies the notification of a session to the system: the next one
    /// replaces it where the system can, and a click on it comes back with
    /// this.
    pub(crate) fn tag(&self) -> String {
        tag(&self.session)
    }
}

const TAG_PREFIX: &str = "session-";

fn tag(session: &SessionId) -> String {
    format!("{TAG_PREFIX}{session}")
}

/// The session a notification was about, from its tag.
pub(crate) fn session_of_tag(tag: &str) -> Option<SessionId> {
    tag.strip_prefix(TAG_PREFIX).map(SessionId::new)
}

/// What to tell the user when a session goes from `before` to `after`:
/// that an agent started waiting for them, or finished its turn. Nothing for
/// a session seen for the first time: only what changes is news.
pub(crate) fn notice(before: Option<&SessionInfo>, after: &SessionInfo) -> Option<Notice> {
    let before = before?;
    if after.exit.is_some() || before.status == after.status {
        return None;
    }
    let what = match after.status {
        Status::Waiting => "is waiting for you",
        // An agent that was doing something has finished; one that goes
        // from idle to done was never seen at work.
        Status::Done if matches!(before.status, Status::Working | Status::Waiting) => "is done",
        _ => return None,
    };
    Some(Notice {
        session: after.id.clone(),
        title: format!("{} {what}", name(after)),
        body: after.status_detail.clone(),
    })
}

/// What to call a session in a sentence. The title a program sets changes
/// with what it does: the name the user chose comes first, then the agent.
fn name(session: &SessionInfo) -> String {
    if !session.name.is_empty() {
        session.name.clone()
    } else if !session.agent.is_empty() {
        format!("{} (session {})", session.agent, session.id)
    } else {
        format!("Session {}", session.id)
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::Exit;
    use gypaete_term::GridSize;

    use super::*;

    fn session(status: Status, detail: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new("3"),
            name: String::new(),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/work".to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: "✳ Review the parser".to_owned(),
            exit: None,
            pid: 0,
            agent: "claude".to_owned(),
            status,
            status_detail: detail.to_owned(),
            status_unix_ms: 0,
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
        }
    }

    #[test]
    fn a_row_says_that_the_host_is_another_build_while_the_program_runs() {
        let hosted = |another, exit| SessionInfo {
            host_is_another_build: another,
            exit,
            ..session(Status::None, "")
        };
        assert!(!has_another_host(&hosted(false, None)));
        assert!(has_another_host(&hosted(true, None)));
        // A session whose program has ended gains nothing from another
        // host.
        assert!(!has_another_host(&hosted(
            true,
            Some(Exit { code: Some(0) })
        )));
    }

    #[test]
    fn a_row_says_what_the_agent_does() {
        assert_eq!(badge(&session(Status::None, "")), None);
        let said = |status, detail| {
            let badge = badge(&session(status, detail)).expect("a badge");
            (badge.tone, badge.text)
        };
        assert_eq!(said(Status::Idle, ""), (Tone::Quiet, "idle".to_owned()));
        assert_eq!(
            said(Status::Working, ""),
            (Tone::Busy, "working".to_owned())
        );
        assert_eq!(
            said(Status::Waiting, "Bash: Run the tests"),
            (Tone::Attention, "waiting · Bash: Run the tests".to_owned())
        );
        assert_eq!(
            said(Status::Done, "All tests pass."),
            (Tone::Finished, "done · All tests pass.".to_owned())
        );

        // A program that ended is that before anything else.
        let exited = SessionInfo {
            exit: Some(Exit { code: Some(2) }),
            ..session(Status::Working, "")
        };
        assert_eq!(
            badge(&exited),
            Some(Badge {
                tone: Tone::Quiet,
                text: "exited 2".to_owned()
            })
        );
    }

    #[test]
    fn the_user_is_told_when_an_agent_waits_or_finishes() {
        let told = |before: Status, after: Status, detail: &str| {
            notice(Some(&session(before, "")), &session(after, detail))
                .map(|notice| (notice.title, notice.body))
        };
        assert_eq!(
            told(Status::Working, Status::Waiting, "Bash: Run the tests"),
            Some((
                "claude (session 3) is waiting for you".to_owned(),
                "Bash: Run the tests".to_owned()
            ))
        );
        assert_eq!(
            told(Status::Working, Status::Done, "All tests pass."),
            Some((
                "claude (session 3) is done".to_owned(),
                "All tests pass.".to_owned()
            ))
        );
        assert!(told(Status::Waiting, Status::Done, "").is_some());
        // Even one that was done and wakes up to ask something.
        assert!(told(Status::Done, Status::Waiting, "").is_some());

        // What is not news: work that starts or goes on, an agent that was
        // never seen at work, the same state again.
        for (before, after) in [
            (Status::None, Status::Idle),
            (Status::Idle, Status::Working),
            (Status::Waiting, Status::Working),
            (Status::Done, Status::Working),
            (Status::Idle, Status::Done),
            (Status::None, Status::Done),
            (Status::Waiting, Status::Waiting),
            (Status::Done, Status::Done),
            (Status::Working, Status::None),
        ] {
            assert_eq!(told(before, after, "x"), None, "{before:?} to {after:?}");
        }
    }

    #[test]
    fn a_session_seen_for_the_first_time_is_not_news() {
        assert_eq!(notice(None, &session(Status::Waiting, "x")), None);
        // Nor one whose program ended.
        let exited = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..session(Status::Done, "")
        };
        assert_eq!(notice(Some(&session(Status::Working, "")), &exited), None);
    }

    #[test]
    fn a_stopped_session_says_so_and_nothing_else() {
        // Whatever it was doing when it stopped, and however it was told.
        let stopped = SessionInfo {
            stopped: true,
            host_is_another_build: true,
            ..session(Status::None, "")
        };
        assert_eq!(
            badge(&stopped),
            Some(Badge {
                tone: Tone::Quiet,
                text: "stopped".to_owned(),
            })
        );
        // That an agent stops with everything else is not news of it.
        assert_eq!(notice(Some(&session(Status::Working, "")), &stopped), None);
        assert_eq!(notice(Some(&session(Status::Waiting, "x")), &stopped), None);

        assert_eq!(
            when_stopped(&stopped),
            "claude (session 3) is stopped. Enter, or a click on it, starts it again."
        );
        let named = SessionInfo {
            name: "api".to_owned(),
            ..stopped.clone()
        };
        assert_eq!(
            when_stopped(&named),
            "api is stopped. Enter, or a click on it, starts it again."
        );

        // Closing it ends nothing, and forgets it.
        assert_eq!(
            before_closing(&stopped),
            "It is stopped. Closing it forgets it, with what its terminal showed."
        );
        assert_eq!(
            before_closing(&session(Status::Working, "")),
            "It is still working. Closing the session ends it."
        );
        assert_eq!(
            before_closing(&session(Status::None, "")),
            "Its program still runs. Closing the session ends it."
        );
    }

    #[test]
    fn a_notification_names_the_session_the_way_the_user_does() {
        let named = SessionInfo {
            name: "api".to_owned(),
            ..session(Status::Waiting, "")
        };
        let notice = notice(Some(&session(Status::Working, "")), &named).expect("news");
        assert_eq!(notice.title, "api is waiting for you");
        assert_eq!(notice.tag(), "session-3");
        assert_eq!(session_of_tag(&notice.tag()), Some(SessionId::new("3")));
        assert_eq!(session_of_tag("something else"), None);

        let plain = SessionInfo {
            agent: String::new(),
            ..session(Status::Waiting, "")
        };
        let notice = super::notice(Some(&session(Status::Working, "")), &plain).expect("news");
        assert_eq!(notice.title, "Session 3 is waiting for you");
    }
}
