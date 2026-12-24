//! What the window says of the status of a session: on its tab, on the
//! line of its place in the list, and to a user who is looking elsewhere.

use gypaete_client::{Handover, HandoverStep, Question, Readiness, SessionId, SessionInfo, Status};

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

/// The state of a session as a drawing can tell it, at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A program that is no agent, and runs.
    Program,
    Idle,
    Working,
    /// The user is waited for: by an agent that cannot go on, or by a
    /// question that is open.
    Waiting,
    /// Its agent ended its turn. It may have finished, or have asked
    /// something in its text: nothing tells one from the other.
    Over,
    /// The work was said to be ready, or what was asked is over.
    Done,
    /// The program has ended, well or badly.
    Ended,
    Failed,
    /// Nothing runs until it is started again.
    Stopped,
}

pub(crate) fn mark(session: &SessionInfo) -> Mark {
    if session.stopped {
        return Mark::Stopped;
    }
    if let Some(exit) = session.exit {
        return match exit.code {
            Some(0) => Mark::Ended,
            _ => Mark::Failed,
        };
    }
    match session.status {
        Status::None => Mark::Program,
        Status::Idle => Mark::Idle,
        Status::Working => Mark::Working,
        Status::Waiting => Mark::Waiting,
        Status::Done => Mark::Over,
    }
}

/// The mark of a place: that of the state its line tells, as [`of_place`]
/// chooses it. None where there is no tab.
pub(crate) fn mark_of_place(tabs: &[&SessionInfo]) -> Option<Mark> {
    if tabs.is_empty() {
        return None;
    }
    let told = of_place(tabs.iter().copied()).map(|badge| badge.tone);
    Some(match told {
        Some(Tone::Attention) => Mark::Waiting,
        Some(Tone::Busy) => Mark::Working,
        Some(Tone::Finished) => Mark::Over,
        Some(Tone::Quiet) if tabs.iter().all(|tab| tab.stopped) => Mark::Stopped,
        Some(Tone::Quiet) => Mark::Idle,
        None if tabs.iter().all(|tab| tab.exit.is_some()) => Mark::Ended,
        None => Mark::Program,
    })
}

/// What is said of a session besides its name, or of a place besides its
/// own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Badge {
    pub(crate) tone: Tone,
    /// The state in a word or two, then what the agent said with it.
    pub(crate) text: String,
}

/// What is said of a session that is stopped.
pub(crate) const STOPPED: &str = "stopped";

/// What the line of a place says: what its tabs say, or whether its work is
/// ready to be merged. An agent that works or that waits comes first: what
/// was ready may not be for long. One that is done has said less than that
/// its work is ready.
pub(crate) fn of_line(tabs: &[&SessionInfo], readiness: Option<&Readiness>) -> Option<Badge> {
    match readiness {
        Some(readiness) if !is_going_on(tabs) => Some(ready_badge(readiness)),
        _ => of_place(tabs.iter().copied()),
    }
}

/// What the line of a place says of the sessions its agents propose, for
/// who does not look at it: nothing while one of them waits, which asks for
/// more.
pub(crate) fn proposed(tabs: &[&SessionInfo]) -> Option<String> {
    let proposals: Vec<_> = tabs.iter().flat_map(|tab| &tab.proposals).collect();
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    match proposals[..] {
        [] => None,
        [one] => Some(format!("proposes a session · {}", one.summary)),
        _ => Some(format!("proposes {} sessions", proposals.len())),
    }
}

/// What the line of a place says of the questions that are open there, the
/// oldest first, unless an agent waits: it cannot go on without the user.
pub(crate) fn asking(tabs: &[&SessionInfo], questions: &[&Question]) -> Option<String> {
    let first = questions.first()?;
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    let works = tabs.iter().any(|tab| mark(tab) == Mark::Working);
    let asks = if works { "working, asks" } else { "asks" };
    let more = match (questions.len(), first.queries.len()) {
        (1, 0 | 1) => String::new(),
        (1, asked) => format!(", {asked} questions"),
        (count, _) => format!(", and {} more", count - 1),
    };
    Some(format!("{asks} · {}{more}", first.title))
}

/// What the line of a place says when something that was asked there, and
/// that its agent passed on, reached nobody. It could be forgotten: nothing
/// else says it.
pub(crate) fn lost(tabs: &[&SessionInfo]) -> Option<String> {
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    let of_tab = |tab: &&SessionInfo| {
        let lost =
            |one: &&Handover| one.from == tab.id && matches!(one.step, HandoverStep::Lost(_));
        tab.handovers.iter().find(lost).cloned()
    };
    let one = tabs.iter().find_map(of_tab)?;
    Some(format!("not handed over · {}", one.summary))
}

/// Whether any agent of a place works, or waits for the user.
fn is_going_on(tabs: &[&SessionInfo]) -> bool {
    tabs.iter()
        .any(|tab| matches!(mark(tab), Mark::Working | Mark::Waiting))
}

/// So many commits, in words.
pub(crate) fn commits_in_words(count: u64) -> String {
    match count {
        1 => "1 commit".to_owned(),
        _ => format!("{count} commits"),
    }
}

fn ready_badge(readiness: &Readiness) -> Badge {
    let state = if readiness.is_merged() {
        "merged"
    } else if readiness.is_ready() {
        "ready to merge"
    } else {
        let commits = commits_in_words(readiness.behind);
        return Badge {
            tone: Tone::Quiet,
            text: format!("no longer ready · {commits} behind"),
        };
    };
    Badge {
        tone: Tone::Finished,
        text: if readiness.summary.is_empty() {
            state.to_owned()
        } else {
            format!("{state} · {}", readiness.summary)
        },
    }
}

/// What the line of a place says of its tabs together: the state that asks
/// the most of the user, and among those that ask as much the one that
/// came last. An agent that waits is told before one that is done, and
/// that one before one that works. A program that ended is not told
/// there: its tab says so. A place whose tabs are all stopped is stopped.
pub(crate) fn of_place<'a>(tabs: impl IntoIterator<Item = &'a SessionInfo>) -> Option<Badge> {
    let mut stopped = None;
    let mut told: Option<((u8, u64), Badge)> = None;
    for tab in tabs {
        let Some(badge) = badge(tab) else {
            stopped = Some(false);
            continue;
        };
        if tab.stopped {
            stopped.get_or_insert(true);
            continue;
        }
        stopped = Some(false);
        if tab.exit.is_some() {
            continue;
        }
        let asks = match badge.tone {
            Tone::Quiet => 0,
            Tone::Busy => 1,
            Tone::Finished => 2,
            Tone::Attention => 3,
        };
        let rank = (asks, tab.status_unix_ms);
        if told.as_ref().is_none_or(|(best, _)| *best < rank) {
            told = Some((rank, badge));
        }
    }
    match (told, stopped) {
        (Some((_, badge)), _) => Some(badge),
        (None, Some(true)) => Some(Badge {
            tone: Tone::Quiet,
            text: STOPPED.to_owned(),
        }),
        (None, _) => None,
    }
}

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
    let mut text = match session.status {
        // Not that it is done: it may have asked something in its text.
        Status::Done => "turn over",
        status => status.as_str(),
    }
    .to_owned();
    if !session.status_detail.is_empty() {
        text.push_str(" · ");
        text.push_str(&session.status_detail);
    }
    Some(Badge { tone, text })
}

/// What a tab says of a session whose host is another build of Gypaete
/// than the daemon.
pub(crate) const ANOTHER_HOST: &str = "host of another build";

/// Whether a tab says that the session is kept by a host of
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
        return "Its program has ended. Closing the tab ends it.";
    }
    match session.status {
        Status::Working => "It is still working. Closing the tab ends it.",
        Status::Waiting => "It is waiting for you. Closing the tab ends it.",
        Status::None | Status::Idle | Status::Done => {
            "Its program still runs. Closing the tab ends it."
        }
    }
}

/// What is shown in the place of the terminal of a stopped session, until
/// the session is started again.
pub(crate) const WHEN_STOPPED: &str =
    "This tab is stopped. Enter, or a click here, starts it again.";

/// The same, for a stopped session beside the one that has the keys:
/// Enter is for that one.
pub(crate) const WHEN_STOPPED_BESIDE: &str = "This tab is stopped. A click here starts it again.";

/// What a notification is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum About {
    Session(SessionId),
    /// The worktrees of a repository that are merged at once.
    Merge(String),
}

/// Something worth telling a user who is not looking at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) about: About,
    pub(crate) title: String,
    pub(crate) body: String,
}

impl Notice {
    /// Identifies the notification to the system: the next one
    /// replaces it where the system can, and a click on it comes back with
    /// this.
    pub(crate) fn tag(&self) -> String {
        match &self.about {
            About::Session(session) => format!("{TAG_PREFIX}{session}"),
            About::Merge(repository) => format!("{MERGE_PREFIX}{repository}"),
        }
    }
}

const TAG_PREFIX: &str = "session-";
const MERGE_PREFIX: &str = "merge-";

/// What a notification was about, from its tag.
pub(crate) fn about_of_tag(tag: &str) -> Option<About> {
    let session = tag.strip_prefix(TAG_PREFIX);
    let session = session.map(|session| About::Session(SessionId::new(session)));
    session.or_else(|| {
        let repository = tag.strip_prefix(MERGE_PREFIX)?;
        Some(About::Merge(repository.to_owned()))
    })
}

/// What to tell the user when a session goes from `before` to `after`:
/// that an agent started waiting for them, finished its turn, or proposes to
/// start a session. Nothing for
/// a session seen for the first time: only what changes is news. `place`
/// is where the session is, as the list calls it, or nothing for a session
/// that is in no repository.
pub(crate) fn notice(
    before: Option<&SessionInfo>,
    after: &SessionInfo,
    place: &str,
) -> Option<Notice> {
    let before = before?;
    let known = |id: u64| before.proposals.iter().any(|proposal| proposal.id == id);
    if let Some(proposal) = after.proposals.iter().find(|proposal| !known(proposal.id)) {
        return Some(Notice {
            about: About::Session(after.id.clone()),
            title: format!("{} proposes a new session", name(after, place)),
            body: proposal.summary.clone(),
        });
    }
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
        about: About::Session(after.id.clone()),
        title: format!("{} {what}", name(after, place)),
        body: after.status_detail.clone(),
    })
}

/// What to tell the user when the agent of a session asks them something
/// with a title. `place` is where it is, as for [`notice`].
pub(crate) fn asks(session: &SessionInfo, place: &str, title: &str) -> Notice {
    Notice {
        about: About::Session(session.id.clone()),
        title: format!("{} asks you", name(session, place)),
        body: title.to_owned(),
    }
}

/// What a tab calls its session: the name the user chose, else the title
/// its program set, else the program.
pub(crate) fn label(session: &SessionInfo) -> &str {
    [&session.name, &session.title]
        .into_iter()
        .find(|label| !label.is_empty())
        .map_or_else(|| program(session), String::as_str)
}

/// The same without the sign an agent puts before its title to say that it is
/// at work, for where the mark of the session says so already. Claude Code
/// does not always have it turn.
pub(crate) fn label_without_sign(session: &SessionInfo) -> &str {
    let label = label(session);
    match label.split_once(' ') {
        Some((sign, rest))
            if sign.chars().count() == 1
                && !sign
                    .chars()
                    .any(|sign| sign.is_alphanumeric() || sign.is_ascii())
                && !rest.trim().is_empty() =>
        {
            rest.trim_start()
        }
        _ => label,
    }
}

/// The agent a session runs, by its name, or else its program: Gypaete says
/// which agent it is only of those that report what they do.
pub(crate) fn agent(session: &SessionInfo) -> &str {
    if session.agent.is_empty() {
        program(session)
    } else {
        &session.agent
    }
}

/// The program of a session, by the name of its file: an agent is started
/// from where it was found, which says nothing to who reads a tab.
fn program(session: &SessionInfo) -> &str {
    std::path::Path::new(&session.program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&session.program)
}

/// What to call a session in a sentence: who it is, then where. The title
/// a program sets changes with what it does: the name the user chose comes
/// first, then the agent, then the program.
fn name(session: &SessionInfo, place: &str) -> String {
    let who = [
        session.name.as_str(),
        session.agent.as_str(),
        program(session),
    ]
    .into_iter()
    .find(|who| !who.is_empty())
    .unwrap_or("A program");
    if place.is_empty() {
        who.to_owned()
    } else {
        format!("{who} in {place}")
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
            background_tasks: 0,
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
        }
    }

    #[test]
    fn an_agent_is_known_by_its_name_or_by_its_program() {
        let of = |agent: &str, program: &str| {
            let session = SessionInfo {
                agent: agent.to_owned(),
                program: program.to_owned(),
                ..session(Status::None, "")
            };
            super::agent(&session).to_owned()
        };
        assert_eq!(of("claude", "/bin/wrapper"), "claude");
        assert_eq!(of("", "/usr/bin/opencode"), "opencode");
        assert_eq!(of("", "vibe"), "vibe");
        assert_eq!(of("", "/bin/bash"), "bash");
    }

    #[test]
    fn the_sign_an_agent_puts_before_its_title_is_left_out() {
        let called = |title: &str| {
            let session = SessionInfo {
                title: title.to_owned(),
                ..session(Status::Working, "")
            };
            label_without_sign(&session).to_owned()
        };
        assert_eq!(called("✳ Review the parser"), "Review the parser");
        assert_eq!(called("◐ Review the parser"), "Review the parser");
        // A word of one letter, what is typed in a shell, and a sign alone.
        assert_eq!(called("À faire"), "À faire");
        assert_eq!(called("à faire"), "à faire");
        assert_eq!(called("~ sh"), "~ sh");
        assert_eq!(called("✳ "), "✳ ");
        assert_eq!(called(""), "claude");
    }

    #[test]
    fn the_user_is_told_once_of_what_an_agent_proposes() {
        let proposing = |status, ids: &[u64]| SessionInfo {
            proposals: ids
                .iter()
                .map(|id| gypaete_client::Proposal {
                    id: *id,
                    summary: format!("Task {id}"),
                    ..gypaete_client::Proposal::default()
                })
                .collect(),
            ..session(status, "")
        };
        let [none, one, two] = [&[][..], &[7], &[7, 8]].map(|ids| proposing(Status::Working, ids));
        let told = |before, after| notice(Some(before), after, "").map(|notice| notice.body);
        assert_eq!(told(&none, &one), Some("Task 7".to_owned()));
        assert_eq!(told(&one, &two), Some("Task 8".to_owned()));
        assert_eq!(told(&one, &one), None);
        // One that was answered is no news.
        assert_eq!(told(&two, &one), None);

        assert_eq!(proposed(&[&none]), None);
        let words = proposed(&[&none, &one]).expect("it is said");
        assert_eq!(words, "proposes a session · Task 7");
        let words = proposed(&[&two]).expect("it is said");
        assert_eq!(words, "proposes 2 sessions");
        // An agent that waits for an answer comes first.
        let waiting = session(Status::Waiting, "");
        assert_eq!(proposed(&[&one, &waiting]), None);
    }

    #[test]
    fn a_place_says_that_its_work_is_ready_unless_an_agent_goes_on() {
        let ready = Readiness {
            summary: "the wheel scrolls".to_owned(),
            ahead: 2,
            behind: 0,
            session: None,
        };
        let behind = Readiness {
            behind: 1,
            ..ready.clone()
        };
        let without_words = Readiness {
            ahead: 1,
            ..Readiness::default()
        };
        // Whatever the main working tree has besides.
        let merged = Readiness {
            ahead: 0,
            ..behind.clone()
        };
        let done = session(Status::Done, "Committed.");
        let working = session(Status::Working, "");
        let waiting = session(Status::Waiting, "");
        let said =
            |tabs: &[&SessionInfo], readiness| of_line(tabs, readiness).map(|badge| badge.text);
        let words = "ready to merge · the wheel scrolls".to_owned();
        // With an agent that is done, and with no tab at all.
        assert_eq!(said(&[&done], Some(&ready)), Some(words.clone()));
        assert_eq!(said(&[], Some(&ready)), Some(words));
        assert_eq!(
            said(&[], Some(&without_words)).as_deref(),
            Some("ready to merge")
        );
        assert_eq!(
            said(&[&done], Some(&merged)).as_deref(),
            Some("merged · the wheel scrolls")
        );
        // What goes on is told first.
        assert_eq!(said(&[&working], Some(&ready)), Some("working".to_owned()));
        // Also when another agent there is done: it is told as if nothing
        // had been said to be ready.
        assert_eq!(
            said(&[&done, &working], Some(&ready)),
            said(&[&done, &working], None)
        );
        assert_eq!(said(&[&waiting], Some(&ready)), Some("waiting".to_owned()));
        assert_eq!(
            said(&[], Some(&behind)),
            Some("no longer ready · 1 commit behind".to_owned())
        );
        assert_eq!(said(&[], None), None);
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
            said(Status::Working, "in background: Build it"),
            (Tone::Busy, "working · in background: Build it".to_owned())
        );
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
            (Tone::Finished, "turn over · All tests pass.".to_owned())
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
    fn a_mark_tells_the_state_and_what_comes_before_it() {
        assert_eq!(mark(&session(Status::None, "")), Mark::Program);
        assert_eq!(mark(&session(Status::Waiting, "")), Mark::Waiting);
        let ended = |code| SessionInfo {
            exit: Some(Exit { code }),
            ..session(Status::Working, "")
        };
        assert_eq!(mark(&ended(Some(0))), Mark::Ended);
        assert_eq!(mark(&ended(Some(2))), Mark::Failed);
        assert_eq!(mark(&ended(None)), Mark::Failed);
        let stopped = SessionInfo {
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
            ..ended(Some(2))
        };
        assert_eq!(mark(&stopped), Mark::Stopped);
    }

    #[test]
    fn the_user_is_told_when_an_agent_waits_or_finishes() {
        let told = |before: Status, after: Status, detail: &str| {
            notice(Some(&session(before, "")), &session(after, detail), "")
                .map(|notice| (notice.title, notice.body))
        };
        assert_eq!(
            told(Status::Working, Status::Waiting, "Bash: Run the tests"),
            Some((
                "claude is waiting for you".to_owned(),
                "Bash: Run the tests".to_owned()
            ))
        );
        assert_eq!(
            told(Status::Working, Status::Done, "All tests pass."),
            Some(("claude is done".to_owned(), "All tests pass.".to_owned()))
        );
        assert!(told(Status::Waiting, Status::Done, "").is_some());
        // A turn that left tasks in the background is no end to tell.
        assert_eq!(
            told(Status::Working, Status::Working, "in background: Build it"),
            None
        );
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
        assert_eq!(notice(None, &session(Status::Waiting, "x"), ""), None);
        // Nor one whose program ended.
        let exited = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..session(Status::Done, "")
        };
        assert_eq!(
            notice(Some(&session(Status::Working, "")), &exited, ""),
            None
        );
    }

    #[test]
    fn the_line_of_a_place_says_what_asks_the_most_of_the_user() {
        let at = |status, detail: &str, when| SessionInfo {
            status_unix_ms: when,
            ..session(status, detail)
        };
        let said = |tabs: &[SessionInfo]| of_place(tabs).map(|badge| (badge.tone, badge.text));
        // No tab, or only programs that say nothing of themselves.
        assert_eq!(said(&[]), None);
        assert_eq!(said(&[session(Status::None, "")]), None);

        let working = at(Status::Working, "", 50);
        let done = at(Status::Done, "ok", 40);
        let waiting = at(Status::Waiting, "Bash: rm", 10);
        let idle = at(Status::Idle, "", 60);
        assert_eq!(
            said(&[idle.clone(), session(Status::None, "")]),
            Some((Tone::Quiet, "idle".to_owned()))
        );
        assert_eq!(
            said(&[idle.clone(), working.clone()]),
            Some((Tone::Busy, "working".to_owned()))
        );
        assert_eq!(
            said(&[working.clone(), done.clone(), idle.clone()]),
            Some((Tone::Finished, "turn over · ok".to_owned()))
        );
        // Whatever came since, the one that waits is waited for.
        assert_eq!(
            said(&[working.clone(), waiting.clone(), done.clone()]),
            Some((Tone::Attention, "waiting · Bash: rm".to_owned()))
        );
        // Of two that ask as much, the one that came last.
        let later = at(Status::Waiting, "Edit: main.rs", 20);
        assert_eq!(
            said(&[later, waiting.clone()]),
            Some((Tone::Attention, "waiting · Edit: main.rs".to_owned()))
        );

        // A program that ended says so on its tab, not for its place.
        let exited = SessionInfo {
            exit: Some(Exit { code: Some(1) }),
            ..session(Status::Waiting, "x")
        };
        assert_eq!(said(std::slice::from_ref(&exited)), None);
        assert_eq!(
            said(&[exited.clone(), working.clone()]),
            Some((Tone::Busy, "working".to_owned()))
        );
        // A place is stopped when all of its tabs are.
        let stopped = SessionInfo {
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
            ..session(Status::None, "")
        };
        assert_eq!(
            said(&[stopped.clone(), stopped.clone()]),
            Some((Tone::Quiet, STOPPED.to_owned()))
        );
        assert_eq!(said(&[stopped.clone(), session(Status::None, "")]), None);
        assert_eq!(said(&[stopped.clone(), exited]), None);
        assert_eq!(
            said(&[stopped, working]),
            Some((Tone::Busy, "working".to_owned()))
        );
    }

    #[test]
    fn a_stopped_session_says_so_and_nothing_else() {
        // Whatever it was doing when it stopped, and however it was told.
        let stopped = SessionInfo {
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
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
        assert_eq!(
            notice(Some(&session(Status::Working, "")), &stopped, ""),
            None
        );
        assert_eq!(
            notice(Some(&session(Status::Waiting, "x")), &stopped, ""),
            None
        );

        // Closing it ends nothing, and forgets it.
        assert_eq!(
            before_closing(&stopped),
            "It is stopped. Closing it forgets it, with what its terminal showed."
        );
        assert_eq!(
            before_closing(&session(Status::Working, "")),
            "It is still working. Closing the tab ends it."
        );
        assert_eq!(
            before_closing(&session(Status::None, "")),
            "Its program still runs. Closing the tab ends it."
        );
    }

    #[test]
    fn a_notification_names_the_session_the_way_the_user_does() {
        let named = SessionInfo {
            name: "api".to_owned(),
            ..session(Status::Waiting, "")
        };
        let notice = notice(Some(&session(Status::Working, "")), &named, "").expect("news");
        assert_eq!(notice.title, "api is waiting for you");
        assert_eq!(notice.tag(), "session-3");
        assert_eq!(about_of_tag(&notice.tag()), Some(notice.about.clone()));
        assert_eq!(about_of_tag("something else"), None);
        let of_a_merge = Notice {
            about: About::Merge("app".to_owned()),
            ..notice
        };
        assert_eq!(about_of_tag(&of_a_merge.tag()), Some(of_a_merge.about));

        // Where it is tells it from the others that have the same name.
        let working = session(Status::Working, "");
        let waiting = session(Status::Waiting, "");
        let placed = super::notice(Some(&working), &waiting, "app › fix/scroll").expect("news");
        assert_eq!(
            placed.title,
            "claude in app › fix/scroll is waiting for you"
        );
        let plain = SessionInfo {
            agent: String::new(),
            ..session(Status::Waiting, "")
        };
        let notice = super::notice(Some(&working), &plain, "").expect("news");
        assert_eq!(notice.title, "claude is waiting for you");
        let nameless = SessionInfo {
            program: String::new(),
            ..plain
        };
        let notice = super::notice(Some(&working), &nameless, "app › main").expect("news");
        assert_eq!(notice.title, "A program in app › main is waiting for you");
    }

    #[test]
    fn a_tab_is_called_by_what_its_session_is_called() {
        // The title the program set, which says what it is doing.
        let titled = session(Status::None, "");
        assert_eq!(label(&titled), "✳ Review the parser");
        // The name the user chose, before anything else.
        let named = SessionInfo {
            name: "api".to_owned(),
            ..titled.clone()
        };
        assert_eq!(label(&named), "api");
        // The program, by the name of its file, until it sets a title.
        let started = SessionInfo {
            title: String::new(),
            program: "/etc/profiles/per-user/someone/bin/claude".to_owned(),
            agent: String::new(),
            ..titled
        };
        assert_eq!(label(&started), "claude");
        let working = session(Status::Working, "");
        let waiting = SessionInfo {
            status: Status::Waiting,
            ..started.clone()
        };
        let notice = notice(Some(&working), &waiting, "").expect("news");
        assert_eq!(notice.title, "claude is waiting for you");
        let nameless = SessionInfo {
            program: String::new(),
            ..started
        };
        assert_eq!(label(&nameless), "");
    }
}
