//! What the window says of the status of a session: on its tab, on the
//! line of its place in the list, and to a user who is looking elsewhere.

use gypaete_client::{
    Handover, HandoverStep, Question, Readiness, SessionId, SessionInfo, Status, program_name,
};

use crate::review;
use crate::voices::Voices;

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
    /// The state in a word or two, which the application says, then what
    /// the agent said with it.
    pub(crate) text: Voices,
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
/// more. `left` is what waits there since the sessions that proposed it
/// were closed.
pub(crate) fn proposed(tabs: &[&SessionInfo], left: &[gypaete_client::Proposal]) -> Option<Voices> {
    let of_tabs = tabs.iter().flat_map(|tab| &tab.proposals);
    let proposals: Vec<_> = of_tabs.chain(left).collect();
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    match proposals[..] {
        [] => None,
        [one] => Some(Voices::ours("proposes a session").then_theirs(&one.summary)),
        _ => Some(Voices::ours(format!(
            "proposes {} sessions",
            proposals.len()
        ))),
    }
}

/// What a tab says of what its agent proposes, while its terminal, where it
/// is shown, is not on the screen.
pub(crate) fn proposes(tab: &SessionInfo) -> Option<String> {
    match tab.proposals.len() {
        0 => None,
        1 => Some("proposes".to_owned()),
        count => Some(format!("proposes {count}")),
    }
}

/// What is said of a worktree whose work was said to be ready while its agent
/// asks something: ready alone would be taken for nothing left to do.
pub(crate) const READY_BUT_WAITS: &str = "ready, but waits for your answer";

/// The same once the user answered, until its agent has the answer: it may
/// have more to do then.
pub(crate) const READY_BUT_ANSWERED: &str = "ready, but your answer is on its way";

/// What the line of a place says of the questions that are open there, the
/// oldest first, unless an agent waits: it cannot go on without the user.
/// `ready` is whether the work there is ready to be merged.
pub(crate) fn asking(
    tabs: &[&SessionInfo],
    questions: &[&Question],
    ready: bool,
) -> Option<Voices> {
    let first = questions.first()?;
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    let works = tabs.iter().any(|tab| mark(tab) == Mark::Working);
    let asks = match (works, ready) {
        (true, _) => "working, asks",
        (false, true) => READY_BUT_WAITS,
        (false, false) => "asks",
    };
    let more = match (questions.len(), first.queries.len()) {
        (1, 0 | 1) => String::new(),
        (1, asked) => format!(", {asked} questions"),
        (count, _) => format!(", and {} more", count - 1),
    };
    Some(Voices::ours(asks).then_theirs(&first.title).and_ours(more))
}

/// What the line of a place says when something that was asked there, and
/// that its agent passed on, reached nobody. It could be forgotten: nothing
/// else says it.
pub(crate) fn lost(tabs: &[&SessionInfo]) -> Option<Voices> {
    if tabs.iter().any(|tab| mark(tab) == Mark::Waiting) {
        return None;
    }
    let of_tab = |tab: &&SessionInfo| {
        let lost =
            |one: &&Handover| one.from == tab.id && matches!(one.step, HandoverStep::Lost(_));
        tab.handovers.iter().find(lost).cloned()
    };
    let one = tabs.iter().find_map(of_tab)?;
    Some(Voices::ours("not handed over").then_theirs(&one.summary))
}

/// Whether any agent of a place works, or waits for the user. Its reviewer
/// does not count: what it does is said of what is ready.
fn is_going_on(tabs: &[&SessionInfo]) -> bool {
    tabs.iter()
        .any(|tab| !review::is_reviewer(tab) && matches!(mark(tab), Mark::Working | Mark::Waiting))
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
        if let Some(reviewed) = &readiness.review {
            let (state, tone) = review::on_the_line(reviewed);
            return Badge {
                tone,
                text: Voices::ours(state).then_theirs(&readiness.summary),
            };
        }
        "ready to merge"
    } else {
        let commits = commits_in_words(readiness.behind);
        return Badge {
            tone: Tone::Quiet,
            text: Voices::ours(format!("no longer ready · {commits} behind")),
        };
    };
    Badge {
        tone: Tone::Finished,
        text: Voices::ours(state).then_theirs(&readiness.summary),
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
            text: Voices::ours(STOPPED),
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
            text: Voices::ours(STOPPED),
        });
    }
    if let Some(exit) = session.exit {
        return Some(Badge {
            tone: Tone::Quiet,
            text: match exit.code {
                Some(code) => Voices::ours(format!("exited {code}")),
                None => Voices::ours("exited"),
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
    let state = match session.status {
        // Not that it is done: it may have asked something in its text.
        Status::Done => "turn over",
        status => status.as_str(),
    };
    let text = Voices::ours(state).then_theirs(&session.status_detail);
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
    /// A branch of a repository that was pushed.
    Push(String),
    /// What the page of a project shows.
    Project(String),
}

/// Something worth telling a user who is not looking at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) about: About,
    pub(crate) title: String,
    pub(crate) body: String,
}

impl About {
    /// Identifies a notification to the system: the next one
    /// replaces it where the system can, and a click on it comes back with
    /// this.
    pub(crate) fn tag(&self) -> String {
        match self {
            About::Session(session) => format!("{TAG_PREFIX}{session}"),
            About::Merge(repository) => format!("{MERGE_PREFIX}{repository}"),
            About::Push(repository) => format!("{PUSH_PREFIX}{repository}"),
            About::Project(repository) => format!("{PROJECT_PREFIX}{repository}"),
        }
    }
}

const TAG_PREFIX: &str = "session-";
const MERGE_PREFIX: &str = "merge-";
const PUSH_PREFIX: &str = "push-";
const PROJECT_PREFIX: &str = "project-";

/// What a notification was about, from its tag.
pub(crate) fn about_of_tag(tag: &str) -> Option<About> {
    let session = tag.strip_prefix(TAG_PREFIX);
    let session = session.map(|session| About::Session(SessionId::new(session)));
    let merge = tag.strip_prefix(MERGE_PREFIX);
    let push = tag.strip_prefix(PUSH_PREFIX);
    let project = tag.strip_prefix(PROJECT_PREFIX);
    session
        .or_else(|| Some(About::Merge(merge?.to_owned())))
        .or_else(|| Some(About::Push(push?.to_owned())))
        .or_else(|| Some(About::Project(project?.to_owned())))
}

/// What a tab calls its session: the name the user chose, else the title
/// its program set, else the program. Claude Code is called as it calls itself
/// in its terminal, where it says so from the start.
pub(crate) fn label(session: &SessionInfo) -> &str {
    [&session.name, &session.title]
        .into_iter()
        .find(|label| !label.is_empty())
        .map_or_else(
            || match session.agent.as_str() {
                "claude" => "Claude Code",
                _ => program_name(session),
            },
            String::as_str,
        )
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
        program_name(session)
    } else {
        &session.agent
    }
}

/// The model an agent says it runs, as the agent itself writes it to its
/// user: Claude Code says `Opus 5.5` of `claude-opus-5-5`. A name of
/// another form is left as it is. `None` while it said none.
pub(crate) fn model_name(session: &SessionInfo) -> Option<String> {
    let model = session.model.as_str();
    if model.is_empty() {
        return None;
    }
    let claude = model.strip_prefix("claude-").and_then(|rest| {
        let mut words = rest.split('-');
        let kind = words.next()?;
        let (major, minor) = (words.next()?, words.next()?);
        let is_number = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
        if words.next().is_some() || !is_number(major) || !is_number(minor) {
            return None;
        }
        let mut letters = kind.chars();
        let first = letters.next()?.to_uppercase();
        Some(format!("{first}{} {major}.{minor}", letters.as_str()))
    });
    Some(claude.unwrap_or_else(|| model.to_owned()))
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Card, Exit};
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

    #[test]
    fn a_model_is_named_as_its_agent_names_it() {
        let named = |model: &str| {
            let session = SessionInfo {
                model: model.to_owned(),
                ..session(Status::Working, "")
            };
            model_name(&session)
        };
        assert_eq!(named(""), None);
        assert_eq!(named("claude-opus-5-5").as_deref(), Some("Opus 5.5"));
        assert_eq!(named("claude-haiku-5-5").as_deref(), Some("Haiku 5.5"));
        assert_eq!(named("claude-fable-5-2").as_deref(), Some("Fable 5.2"));
        // A name of another form is not guessed at.
        assert_eq!(named("gpt-5.6-luna").as_deref(), Some("gpt-5.6-luna"));
        assert_eq!(
            named("claude-opus-5-5-20261101").as_deref(),
            Some("claude-opus-5-5-20261101")
        );
        assert_eq!(
            named("claude-opus-5-5[1m]").as_deref(),
            Some("claude-opus-5-5[1m]")
        );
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
        assert_eq!(called(""), "Claude Code");
    }

    #[test]
    fn a_place_says_what_its_agents_propose() {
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
        assert_eq!(proposed(&[&none], &[]), None);
        let words = proposed(&[&none, &one], &[]).expect("it is said");
        assert_eq!(words, "proposes a session · Task 7");
        let words = proposed(&[&two], &[]).expect("it is said");
        assert_eq!(words, "proposes 2 sessions");
        // An agent that waits for an answer comes first.
        let waiting = session(Status::Waiting, "");
        assert_eq!(proposed(&[&one, &waiting], &[]), None);
        // A tab says how many, where its terminal is not on the screen.
        assert_eq!(proposes(&none), None);
        assert_eq!(proposes(&one).as_deref(), Some("proposes"));
        assert_eq!(proposes(&two).as_deref(), Some("proposes 2"));
    }

    #[test]
    fn a_place_says_that_its_work_is_ready_unless_an_agent_goes_on() {
        let ready = Readiness {
            summary: "the wheel scrolls".to_owned(),
            ahead: 2,
            behind: 0,
            session: None,
            goes_with_main: false,
            in_the_way_of: None,
            review: None,
            card: Card::default(),
            pictures: None,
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
        let said = |tabs: &[&SessionInfo], readiness| {
            of_line(tabs, readiness).map(|badge| badge.text.to_string())
        };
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
        // Unless what main got goes with it: it is tested with it once merged.
        let goes = Readiness {
            goes_with_main: true,
            in_the_way_of: None,
            ..behind.clone()
        };
        assert_eq!(
            said(&[], Some(&goes)),
            Some("ready to merge · the wheel scrolls".to_owned())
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
            (badge.tone, badge.text.to_string())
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
                text: Voices::ours("exited 2")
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
    fn the_line_of_a_place_says_what_asks_the_most_of_the_user() {
        let at = |status, detail: &str, when| SessionInfo {
            status_unix_ms: when,
            ..session(status, detail)
        };
        let said =
            |tabs: &[SessionInfo]| of_place(tabs).map(|badge| (badge.tone, badge.text.to_string()));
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
                text: Voices::ours("stopped"),
            })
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
    fn a_notification_comes_back_with_what_it_is_about() {
        let session = About::Session(SessionId::new("3"));
        let merge = About::Merge("app".to_owned());
        let push = About::Push("app".to_owned());
        assert_eq!(session.tag(), "session-3");
        for about in [session, merge, push] {
            assert_eq!(about_of_tag(&about.tag()), Some(about));
        }
        assert_eq!(about_of_tag("something else"), None);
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
        // An agent that has no terminal to set one is called as in its own.
        let agent = SessionInfo {
            agent: "claude".to_owned(),
            ..started.clone()
        };
        assert_eq!(label(&agent), "Claude Code");
        let nameless = SessionInfo {
            program: String::new(),
            ..started
        };
        assert_eq!(label(&nameless), "");
    }
}
