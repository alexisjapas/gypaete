//! What the icon shows for what it knows of the daemon: which eye, a few
//! words, and its menu. Nothing here knows how a notification area is
//! spoken to.

use std::collections::HashSet;

use gypaete_client::names::{bare, computer_of};
use gypaete_client::{Question, SessionId, SessionInfo, Status};
use gypaete_eye::Eye;

/// What a line of the menu that names a session is cut to, in characters:
/// what an agent says with its status can be long, and a menu is not where
/// to read it.
const LINE_CHARACTERS: usize = 72;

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
    /// Open the window, on this session if one is named. One that is open
    /// already comes to the front.
    Open(Option<SessionId>),
    /// Close the windows that are open. The sessions go on, and the next
    /// window is as the last one was left.
    Hide,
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
        /// What agents ask and the user has not answered.
        questions: &'a [Question],
        build: Build,
    },
}

/// What there is on another computer that answers, named by it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Elsewhere<'a> {
    pub(crate) sessions: &'a [SessionInfo],
    /// What agents ask there and the user has not answered.
    pub(crate) questions: &'a [Question],
}

/// Whether something runs in a session. A session whose program has ended is
/// neither waiting nor running, nor is one that is stopped: nothing of them
/// is waited for.
fn runs(session: &&SessionInfo) -> bool {
    session.exit.is_none() && !session.stopped
}

/// What the icon shows. `others` are the other computers that answer: what
/// one that does not was doing is not known. `window` is whether one is
/// open. `failure` is what the last thing the user asked for could not do,
/// said first until they ask for something else.
pub(crate) fn shown(
    daemon: Daemon<'_>,
    others: &[Elsewhere<'_>],
    window: bool,
    failure: Option<&str>,
) -> Shown {
    let mut menu: Vec<Entry> = failure
        .map(|failure| Entry::Said(failure.to_owned()))
        .into_iter()
        .collect();
    if matches!(daemon, Daemon::Absent) && others.is_empty() {
        menu.extend([
            Entry::Said("Gypaete is stopped.".to_owned()),
            Entry::Separator,
            open_or_hide(window),
            remove_this_icon(),
        ]);
        return Shown {
            eye: Eye::Asleep,
            summary: "Stopped".to_owned(),
            menu,
        };
    }

    let (here, build) = match daemon {
        Daemon::Absent => {
            menu.push(Entry::Said(
                "Gypaete is stopped on this computer.".to_owned(),
            ));
            (None, None)
        }
        Daemon::Running {
            sessions,
            questions,
            build,
        } => {
            let here = Elsewhere {
                sessions,
                questions,
            };
            (Some(here), Some(build))
        }
    };
    match build {
        None | Some(Build::Same) => {}
        Some(Build::Other) => menu.push(Entry::Said(
            "The daemon is another build of Gypaete than this icon.".to_owned(),
        )),
        Some(Build::Successor) => {
            menu.push(Entry::Said(
                "This build of Gypaete was replaced.".to_owned(),
            ));
        }
    }
    // This computer first, then the others in the order of their list.
    let everywhere: Vec<Elsewhere<'_>> = here.iter().chain(others).copied().collect();
    let sessions: Vec<&SessionInfo> = everywhere.iter().flat_map(|one| one.sessions).collect();
    let questions: Vec<&Question> = everywhere.iter().flat_map(|one| one.questions).collect();
    let running: Vec<&SessionInfo> = sessions.iter().copied().filter(runs).collect();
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
    // A question waits for the user also when nothing runs where it was
    // asked.
    menu.extend(questions.iter().map(|question| {
        let there = |session: &&&SessionInfo| Some(&session.id) == question.session.as_ref();
        Entry::Line {
            label: asks(question),
            action: Action::Open(sessions.iter().find(there).map(|one| one.id.clone())),
        }
    }));
    let asking = questions
        .iter()
        .map(|question| question.session.as_ref())
        .filter(|session| !waiting.iter().any(|known| Some(&known.id) == *session));
    // A session waits once, whatever it asks.
    let waiting = waiting.len() + asking.collect::<HashSet<_>>().len();
    if !menu.is_empty() {
        menu.push(Entry::Separator);
    }
    menu.push(open_or_hide(window));
    // Not from a build that was replaced: it would bring that build back.
    if matches!(build, Some(Build::Same | Build::Other)) {
        menu.push(Entry::Line {
            label: "Restart Gypaete".to_owned(),
            action: Action::Restart,
        });
    }
    match here {
        None => menu.push(remove_this_icon()),
        // What runs elsewhere goes on.
        Some(here) => menu.push(Entry::Group {
            label: if others.is_empty() {
                "Stop everything".to_owned()
            } else {
                "Stop everything on this computer".to_owned()
            },
            entries: vec![Entry::Line {
                label: match here.sessions.iter().filter(runs).count() {
                    0 => "Stop Gypaete".to_owned(),
                    1 => "Stop the session and Gypaete".to_owned(),
                    count => format!("Stop the {count} sessions and Gypaete"),
                },
                action: Action::Quit,
            }],
        }),
    }

    let mut summary = match running.len() {
        0 => "No session".to_owned(),
        1 => "1 session".to_owned(),
        count => format!("{count} sessions"),
    };
    let computers: HashSet<Option<&str>> = running
        .iter()
        .map(|session| computer_of(session.id.as_str()))
        .collect();
    match (computers.len(), computers.iter().flatten().next()) {
        (1, Some(only)) => summary.push_str(&format!(" on {only}")),
        (0 | 1, _) => {}
        (count, _) => summary.push_str(&format!(" on {count} computers")),
    }
    match waiting {
        0 => {}
        1 => summary.push_str(", 1 waits for you"),
        count => summary.push_str(&format!(", {count} wait for you")),
    }
    Shown {
        eye: Eye::open(waiting, working),
        summary,
        menu,
    }
}

/// The line that ends the icon, when nothing else runs on this computer.
fn remove_this_icon() -> Entry {
    Entry::Line {
        label: "Remove this icon".to_owned(),
        action: Action::Quit,
    }
}

/// The line that opens the window, or that hides the one that is open.
fn open_or_hide(window: bool) -> Entry {
    let (label, action) = if window {
        ("Hide Gypaete", Action::Hide)
    } else {
        ("Open Gypaete", Action::Open(None))
    };
    Entry::Line {
        label: label.to_owned(),
        action,
    }
}

/// The line of a session whose agent waits for the user: which one, and
/// what it said it waits for.
fn waits(session: &SessionInfo) -> String {
    // The title a program sets changes with what it does: the name the
    // user chose comes first, then the agent.
    let id = bare(session.id.as_str());
    let name = if !session.name.is_empty() {
        session.name.clone()
    } else if !session.agent.is_empty() {
        format!("{} (session {id})", session.agent)
    } else {
        format!("Session {id}")
    };
    let name = on_its_computer(name, session.id.as_str());
    let line = if session.status_detail.is_empty() {
        format!("{name} waits for you")
    } else {
        format!("{name} waits: {}", session.status_detail)
    };
    cut(line)
}

/// The line of a question: where it is asked, and what it is about.
fn asks(question: &Question) -> String {
    let place = [question.worktree.as_str(), bare(&question.repository)]
        .into_iter()
        .find(|place| !place.is_empty())
        .unwrap_or("An agent");
    let place = on_its_computer(place.to_owned(), &question.repository);
    cut(format!("{place} asks: {}", question.title))
}

/// `label` for something called `name`, which says which computer it is of
/// when it is another one.
fn on_its_computer(label: String, name: &str) -> String {
    match computer_of(name) {
        None => label,
        Some(computer) => format!("{label} on {computer}"),
    }
}

fn cut(line: String) -> String {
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
            background_tasks: 0,
            model: String::new(),
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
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
            questions: &[],
            build: Build::Same,
        };
        shown(daemon, false, None)
    }

    #[test]
    fn what_another_computer_does_counts_and_is_not_stopped_from_here() {
        let mine = [
            session("1", Status::Working, ""),
            session("2", Status::None, ""),
        ];
        let theirs = [
            session("desktop/1", Status::Waiting, "Bash: Run the tests"),
            session("desktop/2", Status::Done, ""),
        ];
        let asked = [Question {
            session: Some(SessionId::new("desktop/2")),
            repository: "desktop/gypaete".to_owned(),
            title: "Which name?".to_owned(),
            ..Question::default()
        }];
        let desktop = Elsewhere {
            sessions: &theirs,
            questions: &asked,
        };
        let daemon = Daemon::Running {
            sessions: &mine,
            questions: &[],
            build: Build::Same,
        };
        let open = |id: &str| Action::Open(Some(SessionId::new(id)));
        let waiting = [
            line(
                "claude (session 1) on desktop waits: Bash: Run the tests",
                open("desktop/1"),
            ),
            line("gypaete on desktop asks: Which name?", open("desktop/2")),
        ];
        let both = super::shown(daemon, &[desktop], false, None);
        assert_eq!(both.eye, Eye::Attention);
        assert_eq!(both.summary, "4 sessions on 2 computers, 2 wait for you");
        assert_eq!(both.menu[..2], waiting);
        assert_eq!(
            both.menu[3..],
            [
                line("Open Gypaete", Action::Open(None)),
                line("Restart Gypaete", Action::Restart),
                Entry::Group {
                    label: "Stop everything on this computer".to_owned(),
                    entries: vec![line("Stop the 2 sessions and Gypaete", Action::Quit)],
                },
            ]
        );

        // Nothing runs here, and it does there.
        let there = super::shown(Daemon::Absent, &[desktop], false, None);
        assert_eq!(there.eye, Eye::Attention);
        assert_eq!(there.summary, "2 sessions on desktop, 2 wait for you");
        assert_eq!(
            there.menu[0],
            Entry::Said("Gypaete is stopped on this computer.".to_owned())
        );
        assert_eq!(there.menu[1..3], waiting);
        assert_eq!(
            there.menu[3..],
            [
                Entry::Separator,
                line("Open Gypaete", Action::Open(None)),
                line("Remove this icon", Action::Quit),
            ]
        );
    }

    /// What is shown with no other computer.
    fn shown(daemon: Daemon<'_>, window: bool, failure: Option<&str>) -> Shown {
        super::shown(daemon, &[], window, failure)
    }

    #[test]
    fn without_a_daemon_the_eye_is_closed() {
        assert_eq!(
            shown(Daemon::Absent, false, None),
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
    fn a_question_waits_for_the_user_as_an_agent_does() {
        let question = |session: &str, title: &str| Question {
            session: Some(SessionId::new(session)),
            repository: "gypaete".to_owned(),
            worktree: "bones".to_owned(),
            title: title.to_owned(),
            ..Question::default()
        };
        let sessions = [
            session("1", Status::Done, "I need an answer."),
            session("2", Status::Waiting, ""),
        ];
        let questions = [
            question("1", "Merge together"),
            question("1", "And then?"),
            question("2", "Which color?"),
            // Its session was closed: it still waits.
            Question {
                worktree: String::new(),
                ..question("9", "Which name?")
            },
        ];
        let daemon = Daemon::Running {
            sessions: &sessions,
            questions: &questions,
            build: Build::Same,
        };
        let told = shown(daemon, false, None);
        assert_eq!(told.summary, "2 sessions, 3 wait for you");
        assert_eq!(told.eye, Eye::open(3, 0));
        let open = |session: Option<&str>| Action::Open(session.map(SessionId::new));
        assert_eq!(
            told.menu[1..6],
            [
                line("bones asks: Merge together", open(Some("1"))),
                line("bones asks: And then?", open(Some("1"))),
                line("bones asks: Which color?", open(Some("2"))),
                line("gypaete asks: Which name?", open(None)),
                Entry::Separator,
            ]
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
                questions: &[],
                build: Build::Other,
            },
            false,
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
                questions: &[],
                build: Build::Successor,
            },
            false,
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
    fn a_window_that_is_open_can_be_hidden_and_not_opened_again() {
        let sessions = [session("2", Status::Waiting, "")];
        let daemon = Daemon::Running {
            sessions: &sessions,
            questions: &[],
            build: Build::Same,
        };
        let open = shown(daemon, true, None);
        assert_eq!(
            open.menu,
            [
                line(
                    "claude (session 2) waits for you",
                    Action::Open(Some(SessionId::new("2")))
                ),
                Entry::Separator,
                line("Hide Gypaete", Action::Hide),
                line("Restart Gypaete", Action::Restart),
                stop("Stop the session and Gypaete"),
            ]
        );
        // The rest is as without a window.
        let hidden = shown(daemon, false, None);
        assert_eq!(hidden.menu[2], line("Open Gypaete", Action::Open(None)));
        assert_eq!((open.eye, open.summary), (hidden.eye, hidden.summary));

        let stopped = shown(Daemon::Absent, true, None);
        assert_eq!(stopped.menu[2], line("Hide Gypaete", Action::Hide));
    }

    #[test]
    fn what_could_not_be_done_is_said_first() {
        let failed = shown(
            Daemon::Absent,
            false,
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
            questions: &[],
            build: Build::Same,
        };
        let failed = shown(daemon, false, Some("Gypaete was not restarted: too old"));
        assert_eq!(
            failed.menu[..2],
            [
                Entry::Said("Gypaete was not restarted: too old".to_owned()),
                Entry::Separator,
            ]
        );
    }
}
