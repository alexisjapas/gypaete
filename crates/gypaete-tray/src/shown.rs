//! What the icon shows for what it knows of the daemon: which eye, a few
//! words, and its menu. Nothing here knows how a notification area is
//! spoken to.

use gypaete_client::{SessionId, SessionInfo, Status};

/// What a line of the menu that names a session is cut to, in characters:
/// what an agent says with its status can be long, and a menu is not where
/// to read it.
const LINE_CHARACTERS: usize = 72;

/// The eye of the bearded vulture, as the icon draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Eye {
    /// Closed: no daemon runs.
    Asleep,
    /// Open: a daemon runs, and no agent works.
    Awake,
    /// Its red globe larger: agents work.
    Working,
    /// Larger still: many do.
    Busy,
    /// Wide open, all red: an agent waits for the user.
    Attention,
}

/// How many agents that work are many.
const MANY: usize = 3;

impl Eye {
    pub(crate) const ALL: [Eye; 5] = [
        Eye::Asleep,
        Eye::Awake,
        Eye::Working,
        Eye::Busy,
        Eye::Attention,
    ];

    /// The eye of a daemon that runs, with this many agents that wait for
    /// the user and that work.
    fn open(waiting: usize, working: usize) -> Self {
        match (waiting, working) {
            (0, 0) => Eye::Awake,
            (0, working) if working < MANY => Eye::Working,
            (0, _) => Eye::Busy,
            _ => Eye::Attention,
        }
    }
}

/// Everything the icon shows at one time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) eye: Eye,
    /// A few words for whoever points at the icon.
    pub(crate) summary: String,
    pub(crate) menu: Vec<Entry>,
}

/// A line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// Something that is said, and that a click does nothing to.
    Said(String),
    /// Something to do.
    Line {
        label: String,
        action: Action,
    },
    Separator,
    /// Lines behind one: it has to be opened before any of them is
    /// clicked, which is how the menu asks whether the user is sure.
    Group {
        label: String,
        entries: Vec<Entry>,
    },
}

/// What the user asks of the icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Open the window, on this session if one is named.
    Open(Option<SessionId>),
    /// Replace the daemon and this icon by those of the build that is
    /// installed. The sessions go on.
    Restart,
    /// Stop every session, the daemon and this icon. The sessions are
    /// kept: the next window lists them, stopped.
    Quit,
}

/// How the daemon compares with the `gypaete` program that goes with the
/// icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Build {
    /// The build of that program, or nothing to compare it with.
    Same,
    /// Another build.
    Other,
    /// Another build, which took the place of the one of this icon.
    Successor,
}

/// What the icon knows of the daemon.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Daemon<'a> {
    /// None runs.
    Absent,
    Running {
        sessions: &'a [SessionInfo],
        build: Build,
    },
}

/// What the icon shows. `failure` is what the last thing the user asked
/// for could not do, said first until they ask for something else.
pub(crate) fn shown(daemon: Daemon<'_>, failure: Option<&str>) -> Shown {
    let mut menu: Vec<Entry> = failure
        .map(|failure| Entry::Said(failure.to_owned()))
        .into_iter()
        .collect();
    let Daemon::Running { sessions, build } = daemon else {
        menu.extend([
            Entry::Said("Gypaete is stopped.".to_owned()),
            Entry::Separator,
            open(),
            Entry::Line {
                label: "Remove this icon".to_owned(),
                action: Action::Quit,
            },
        ]);
        return Shown {
            eye: Eye::Asleep,
            summary: "Stopped".to_owned(),
            menu,
        };
    };

    match build {
        Build::Same => {}
        Build::Other => menu.push(Entry::Said(
            "The daemon is another build of Gypaete than this icon.".to_owned(),
        )),
        Build::Successor => {
            menu.push(Entry::Said(
                "This build of Gypaete was replaced.".to_owned(),
            ));
        }
    }
    // A session whose program has ended is neither waiting nor running.
    // Neither those whose program ended nor those that are stopped: nothing
    // runs in them, and nothing of them is waited for.
    let running: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|session| session.exit.is_none() && !session.stopped)
        .collect();
    let waiting: Vec<&SessionInfo> = running
        .iter()
        .copied()
        .filter(|session| session.status == Status::Waiting)
        .collect();
    let working = running
        .iter()
        .filter(|session| session.status == Status::Working)
        .count();
    menu.extend(waiting.iter().map(|session| Entry::Line {
        label: waits(session),
        action: Action::Open(Some(session.id.clone())),
    }));
    if !menu.is_empty() {
        menu.push(Entry::Separator);
    }
    menu.push(open());
    // Not from a build that was replaced: it would bring that build back.
    if build != Build::Successor {
        menu.push(Entry::Line {
            label: "Restart Gypaete".to_owned(),
            action: Action::Restart,
        });
    }
    menu.push(Entry::Group {
        label: "Stop everything".to_owned(),
        entries: vec![Entry::Line {
            label: match running.len() {
                0 => "Stop Gypaete".to_owned(),
                1 => "Stop the session and Gypaete".to_owned(),
                count => format!("Stop the {count} sessions and Gypaete"),
            },
            action: Action::Quit,
        }],
    });

    let mut summary = match running.len() {
        0 => "No session".to_owned(),
        1 => "1 session".to_owned(),
        count => format!("{count} sessions"),
    };
    match waiting.len() {
        0 => {}
        1 => summary.push_str(", 1 waits for you"),
        count => summary.push_str(&format!(", {count} wait for you")),
    }
    Shown {
        eye: Eye::open(waiting.len(), working),
        summary,
        menu,
    }
}

fn open() -> Entry {
    Entry::Line {
        label: "Open Gypaete".to_owned(),
        action: Action::Open(None),
    }
}

/// The line of a session whose agent waits for the user: which one, and
/// what it said it waits for.
fn waits(session: &SessionInfo) -> String {
    // The title a program sets changes with what it does: the name the
    // user chose comes first, then the agent.
    let name = if !session.name.is_empty() {
        session.name.clone()
    } else if !session.agent.is_empty() {
        format!("{} (session {})", session.agent, session.id)
    } else {
        format!("Session {}", session.id)
    };
    let line = if session.status_detail.is_empty() {
        format!("{name} waits for you")
    } else {
        format!("{name} waits: {}", session.status_detail)
    };
    if line.chars().count() <= LINE_CHARACTERS {
        return line;
    }
    let mut cut: String = line.chars().take(LINE_CHARACTERS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use gypaete_client::Exit;
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, status: Status, detail: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/work".to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: String::new(),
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
            proposals: Vec::new(),
            handovers: Vec::new(),
        }
    }

    fn line(label: &str, action: Action) -> Entry {
        Entry::Line {
            label: label.to_owned(),
            action,
        }
    }

    fn stop(label: &str) -> Entry {
        Entry::Group {
            label: "Stop everything".to_owned(),
            entries: vec![line(label, Action::Quit)],
        }
    }

    fn running(sessions: &[SessionInfo]) -> Shown {
        let daemon = Daemon::Running {
            sessions,
            build: Build::Same,
        };
        shown(daemon, None)
    }

    #[test]
    fn without_a_daemon_the_eye_is_closed() {
        assert_eq!(
            shown(Daemon::Absent, None),
            Shown {
                eye: Eye::Asleep,
                summary: "Stopped".to_owned(),
                menu: vec![
                    Entry::Said("Gypaete is stopped.".to_owned()),
                    Entry::Separator,
                    line("Open Gypaete", Action::Open(None)),
                    line("Remove this icon", Action::Quit),
                ],
            }
        );
    }

    #[test]
    fn with_a_daemon_the_eye_is_open_and_the_menu_is_short() {
        assert_eq!(
            running(&[]),
            Shown {
                eye: Eye::Awake,
                summary: "No session".to_owned(),
                menu: vec![
                    line("Open Gypaete", Action::Open(None)),
                    line("Restart Gypaete", Action::Restart),
                    stop("Stop Gypaete"),
                ],
            }
        );

        // What runs is counted, and what ended is not.
        let ended = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..session("3", Status::Waiting, "")
        };
        let one = running(&[session("1", Status::Working, ""), ended.clone()]);
        assert_eq!(one.eye, Eye::Working);
        assert_eq!(one.summary, "1 session");
        assert_eq!(one.menu[2], stop("Stop the session and Gypaete"));
        let two = running(&[
            session("1", Status::None, ""),
            session("2", Status::Done, "All tests pass."),
            ended,
        ]);
        assert_eq!(two.eye, Eye::Awake);
        assert_eq!(two.summary, "2 sessions");

        // Nor what is stopped, whatever it was doing when it stopped.
        let stopped = SessionInfo {
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
            ..session("4", Status::Waiting, "Bash: Run the tests")
        };
        let only = running(std::slice::from_ref(&stopped));
        assert_eq!(only, running(&[]));
        let with = running(&[session("1", Status::Working, ""), stopped]);
        assert_eq!(with.eye, Eye::Working);
        assert_eq!(with.summary, "1 session");
        assert_eq!(with.menu[2], stop("Stop the session and Gypaete"));
        assert_eq!(two.menu[2], stop("Stop the 2 sessions and Gypaete"));
    }

    #[test]
    fn the_more_agents_work_the_larger_the_eye() {
        let eye = |working: usize| {
            let sessions: Vec<_> = (0..working)
                .map(|id| session(&id.to_string(), Status::Working, ""))
                .collect();
            running(&sessions).eye
        };
        assert_eq!(eye(0), Eye::Awake);
        assert_eq!(eye(1), Eye::Working);
        assert_eq!(eye(2), Eye::Working);
        assert_eq!(eye(3), Eye::Busy);
        assert_eq!(eye(12), Eye::Busy);
    }

    #[test]
    fn an_agent_that_waits_widens_the_eye_and_has_a_line() {
        let named = SessionInfo {
            name: "parser".to_owned(),
            ..session("4", Status::Waiting, "")
        };
        let shown = running(&[
            session("1", Status::Working, ""),
            session("2", Status::Waiting, "Bash: Run the tests"),
            named,
        ]);
        assert_eq!(shown.eye, Eye::Attention);
        assert_eq!(shown.summary, "3 sessions, 2 wait for you");
        assert_eq!(
            shown.menu,
            [
                line(
                    "claude (session 2) waits: Bash: Run the tests",
                    Action::Open(Some(SessionId::new("2")))
                ),
                line(
                    "parser waits for you",
                    Action::Open(Some(SessionId::new("4")))
                ),
                Entry::Separator,
                line("Open Gypaete", Action::Open(None)),
                line("Restart Gypaete", Action::Restart),
                stop("Stop the 3 sessions and Gypaete"),
            ]
        );
        assert_eq!(
            running(&[session("2", Status::Waiting, "")]).summary,
            "1 session, 1 waits for you"
        );

        // What an agent says can be long: the line is cut.
        let long = "Bash: ".to_owned() + &"é".repeat(200);
        let shown = running(&[session("2", Status::Waiting, &long)]);
        let Entry::Line { label, .. } = &shown.menu[0] else {
            panic!("expected a line, got {:?}", shown.menu[0]);
        };
        assert_eq!(label.chars().count(), LINE_CHARACTERS);
        assert!(label.starts_with("claude (session 2) waits: Bash: é"));
        assert!(label.ends_with("é…"));
    }

    #[test]
    fn a_daemon_of_another_build_is_said_and_one_that_replaced_this_is_left_alone() {
        let other = shown(
            Daemon::Running {
                sessions: &[],
                build: Build::Other,
            },
            None,
        );
        assert_eq!(
            other.menu,
            [
                Entry::Said("The daemon is another build of Gypaete than this icon.".to_owned()),
                Entry::Separator,
                line("Open Gypaete", Action::Open(None)),
                line("Restart Gypaete", Action::Restart),
                stop("Stop Gypaete"),
            ]
        );

        // Restarting from the build that was replaced would bring it back.
        let successor = shown(
            Daemon::Running {
                sessions: &[],
                build: Build::Successor,
            },
            None,
        );
        assert_eq!(
            successor.menu,
            [
                Entry::Said("This build of Gypaete was replaced.".to_owned()),
                Entry::Separator,
                line("Open Gypaete", Action::Open(None)),
                stop("Stop Gypaete"),
            ]
        );
    }

    #[test]
    fn what_could_not_be_done_is_said_first() {
        let failed = shown(
            Daemon::Absent,
            Some("The window was not opened: no such file"),
        );
        assert_eq!(
            failed.menu[0],
            Entry::Said("The window was not opened: no such file".to_owned())
        );
        let failed = running(&[]);
        assert_eq!(failed.menu.len(), 3);
        let daemon = Daemon::Running {
            sessions: &[],
            build: Build::Same,
        };
        let failed = shown(daemon, Some("Gypaete was not restarted: too old"));
        assert_eq!(
            failed.menu[..2],
            [
                Entry::Said("Gypaete was not restarted: too old".to_owned()),
                Entry::Separator,
            ]
        );
    }
}
