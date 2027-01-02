//! The `gypaete` command: the daemon, the host of a session, a client for the
//! terminal, and what the hooks of agents run. One program for all of them,
//! so that a daemon always finds the host that goes with it, a client the
//! daemon, and an agent the program that reports for it.

mod args;
mod ask;
mod attach;
mod card;
mod computer;
mod elsewhere;
mod environment;
mod git_remote;
mod others;
mod project;
mod reload;
mod render;
mod tell;
mod topic;
mod tty;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, IsTerminal as _, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::sync::{Arc, LazyLock, mpsc};
use std::time::Duration;

use gypaete_agents::{Agent, foresee, review, shorten};
use gypaete_client::{
    AgentEventKind, Card, Client, ClientError, ClientEvent, Comparison, CreateSession, Document,
    ErrorCode, ForeseenTopic, InWorktree, JoinedMain, OtherMain, PointAnswer, Proposal, Readiness,
    Remains, SessionId, SessionInfo, StartSession, Status, Together, TogetherStep, Update,
    UpdateStep, WorktreeInfo, build_of, daemon_program, replace_daemon,
};
use gypaete_daemon::{
    Daemon, DaemonConfig, DaemonError, GhCli, GitCli, LeakTools, ProcessLauncher, Report,
};
use gypaete_host::HostConfig;
use gypaete_proto::local::{
    MERGING_FOLDER, READY_LINE, REPOSITORY_VARIABLE, REVIEWER_VARIABLE, RuntimeDir,
    SESSION_VARIABLE, TOO_OLD_LINE, WORKTREE_VARIABLE,
};
use gypaete_proto::software;

use crate::args::{Command, Destination, New};
use crate::attach::Ending;
use crate::environment::Environment;
use crate::reload::Kept;

/// How this program names itself to a daemon.
pub(crate) static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete"));

/// How long a hook waits for each thing it expects from the daemon. The
/// agent waits for its hook meanwhile: a report that is lost costs less than
/// an agent that is held up.
const HOOK_PATIENCE: Duration = Duration::from_secs(2);

/// How long a daemon that agreed to stop is given to hang up.
pub(crate) const STOP_PATIENCE: Duration = Duration::from_secs(10);

/// The most a hook reads of what its agent says. A request for a permission
/// carries what the tool was given, which can be a whole file.
const HOOK_INPUT_BYTES: u64 = 16 * 1024 * 1024;

/// The most that is read of what a new agent is asked: more than the daemon
/// takes, which says so.
const MESSAGE_INPUT_BYTES: u64 = 1024 * 1024;

fn main() -> ExitCode {
    software::built_from(option_env!("GYPAETE_COMMIT"));
    logger::init();
    if git_remote::is_asked(std::env::args_os().next().as_ref()) {
        return git_remote::run(&std::env::args_os().skip(1).collect::<Vec<_>>());
    }
    let args = match computer::take(std::env::args_os().skip(1).collect()) {
        Ok(computer::Arguments::Gypaete(args)) => args,
        Ok(computer::Arguments::Link(args)) => return computer::link(args),
        Ok(computer::Arguments::Voice(args)) => return computer::voice(args),
        Err(message) => {
            say(&format!("gypaete: {message}"));
            return ExitCode::from(2);
        }
    };
    let command = match args::parse(args) {
        Ok(command) => command,
        Err(message) => {
            say(&format!("gypaete: {message}\n\n{}", args::USAGE.trim_end()));
            return ExitCode::from(2);
        }
    };
    match run(command) {
        Ok(code) => code,
        Err(message) => {
            say(&format!("gypaete: {message}"));
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode, String> {
    computer::check(&command)?;
    match command {
        Command::Help => print(args::USAGE.trim_end()),
        Command::Topic(command) => return topic::run(command),
        Command::Version => print(&SOFTWARE),
        Command::Daemon { replace } => return daemon(replace),
        Command::DaemonStop if let Some(name) = computer::elsewhere() => {
            computer::stop(name)?;
            say(&format!(
                "The daemon of {name} stopped. Its sessions keep running."
            ));
        }
        Command::DaemonRestart if let Some(name) = computer::elsewhere() => {
            // The link there starts the daemon installed there.
            computer::stop(name)?;
            connect()?;
            say(&format!(
                "The daemon of {name} was replaced. Its sessions keep running."
            ));
        }
        Command::DaemonStop => {
            if stop_daemon(&RuntimeDir::from_env())? {
                say("The daemon stopped. Its sessions keep running.");
            } else {
                say("No daemon is running.");
            }
        }
        Command::DaemonRestart => {
            let directory = RuntimeDir::from_env();
            let program = daemon_program();
            // Only for what is said afterwards: a daemon that ends or
            // starts in between changes the words, not what is done.
            let running = UnixStream::connect(directory.daemon_socket()).is_ok();
            // The daemon of this program takes the place itself: the other
            // clients, which are hung up on and connect again, find it
            // rather than each start the daemon of their own program.
            replace_daemon(&program, &directory).map_err(|error| {
                if error.is_unsupported() {
                    too_old_to_stop(&directory)
                } else {
                    explain(error)
                }
            })?;
            let client = connect()?;
            // It is told by whoever comes next, which can be another
            // program that was asked the same.
            if client.daemon_is_build_of(&program) == Some(false) {
                return Err(
                    "another program replaced the daemon since, and it is not of this build"
                        .to_owned(),
                );
            }
            say(if running {
                "The daemon was replaced. Its sessions keep running."
            } else {
                "No daemon was running: one was started."
            });
        }
        Command::Host(args) => return host(args),
        Command::Hook(args) => return Ok(hook(&args)),
        Command::StatusLine(args) => return Ok(status_line(args)),
        Command::KeepEnvironment(args) => return Ok(keep_environment(args)),
        Command::AfterSetup(args) => return Ok(after_setup(args)),
        Command::RunAgain(args) => return Ok(run_again(args)),
        Command::WithEnvironment(args) => return Ok(with_environment(args)),
        Command::List => {
            let client = connect()?;
            let sessions = client.list_sessions().map_err(explain)?;
            if sessions.is_empty() {
                say("No session.");
            } else {
                let home = std::env::var("HOME").unwrap_or_default();
                print(table(&sessions, &home).trim_end());
            }
            let program = daemon_program();
            if computer::elsewhere().is_some() {
                // The builds of another computer are not those of this one.
            } else if client.daemon_replaced_build_of(&program) == Some(true) {
                // It is this program that is out of date, and the daemon
                // that was put in its place.
                say(
                    "note: the daemon is a build of gypaete that replaced the build of this \
                     program; `gypaete daemon restart` would bring that build back",
                );
            } else if client.daemon_is_build_of(&program) == Some(false) {
                // What this program can do and the daemon cannot is refused
                // when it is asked for: better known before.
                say(
                    "note: the daemon is another build of gypaete than this program; \
                     `gypaete daemon restart` replaces it, and its sessions keep running",
                );
            }
            if let Some(note) = other_hosts(&sessions) {
                say(&note);
            }
        }
        Command::New(new) => return create(&connect()?, new),
        Command::Attach(session) => {
            let client = connect()?;
            start_if_stopped(&client, &session)?;
            return attach_to(&client, &session);
        }
        Command::Close(sessions) => {
            let client = connect()?;
            return Ok(each(sessions, |session| client.close_session(&session)));
        }
        Command::RepoAdd { directory, name } => {
            let directory = match computer::elsewhere() {
                Some(_) => there(directory.as_deref())?
                    .ok_or("on another computer, the directory of the repository is needed")?,
                None => absolute(directory.as_deref())?,
            };
            let added = connect()?
                .add_repository(&directory, &name)
                .map_err(explain)?;
            print(&format!("{}  {}", added.name, added.path));
        }
        Command::RepoList => {
            let repositories = connect()?.list_repositories().map_err(explain)?;
            if repositories.is_empty() {
                say("No repository.");
            } else {
                let home = std::env::var("HOME").unwrap_or_default();
                let mut rows = vec![["NAME", "DIRECTORY"].map(str::to_owned)];
                rows.extend(
                    repositories.iter().map(|repository| {
                        [repository.name.clone(), tilde(&repository.path, &home)]
                    }),
                );
                print(columns(&rows).trim_end());
            }
        }
        Command::RepoRemove(names) => {
            let client = connect()?;
            return Ok(each(names, |name| client.remove_repository(&name)));
        }
        Command::RepoReview { repository, on } => {
            let client = connect()?;
            client.set_review(&repository, on).map_err(explain)?;
            print(if on {
                "Its worktrees are reviewed when they are ready."
            } else {
                "Its worktrees are not reviewed any more."
            });
        }
        Command::RepoPullRequests { repository, on } => {
            let client = connect()?;
            client.set_pull_requests(&repository, on).map_err(explain)?;
            print(if on {
                "Its worktrees are merged by pull request, on GitHub."
            } else {
                "Its worktrees are merged on this machine."
            });
        }
        Command::RepoJoin {
            repository,
            computer,
        } => {
            let client = connect()?;
            let start = StartSession {
                env: own_env(),
                ..StartSession::default()
            };
            let joined = client.join_main(&repository, &computer, start);
            print(&match joined.map_err(explain)? {
                JoinedMain::Said(done) => done,
                JoinedMain::UnderTest => "Both are put together apart, and the main branch goes \
                                          forward by itself once the tests passed."
                    .to_owned(),
                JoinedMain::ToAgent(session) => format!(
                    "The two conflict: the agent of session {} resolves it in the worktree {}.",
                    session.id, session.worktree
                ),
            });
        }
        Command::ReadyHelp => print(card::HELP.trim_end()),
        Command::ReviewedHelp => print(review::VERDICT_HELP.trim_end()),
        Command::ForeseenHelp => print(foresee::HELP),
        Command::Foreseen => {
            let session = std::env::var(SESSION_VARIABLE).ok();
            let session = session.filter(|id| !id.is_empty()).map(SessionId::new);
            let Some(session) = session else {
                return Err(format!(
                    "{SESSION_VARIABLE} is not set: foreseen is for the agent that auto-mode \
                     starts in a session"
                ));
            };
            let foreseen = foresee::parse(&read_message()?).map_err(|why| {
                format!("{why}. Nothing was taken: say it again as foreseen --help says")
            })?;
            let topics = (foreseen.into_iter())
                .map(|(name, files)| ForeseenTopic { name, files })
                .collect();
            let client = connect()?;
            print(&client.foreseen(&session, topics).map_err(explain)?);
        }
        Command::Reviewed => {
            let session = std::env::var(SESSION_VARIABLE).ok();
            let session = session.filter(|id| !id.is_empty()).map(SessionId::new);
            let Some(session) = session else {
                return Err(format!(
                    "{SESSION_VARIABLE} is not set: reviewed is for the reviewer that Gypaete \
                     starts in a session"
                ));
            };
            let text = read_message()?;
            let verdict = review::parse_verdict(&text).map_err(|why| {
                format!("{why}. Nothing was taken: say it again as reviewed --help says")
            })?;
            let client = connect()?;
            print(&client.reviewed(&session, verdict).map_err(explain)?);
        }
        Command::Project { repository } => {
            // Without one, the one this command is typed in.
            let repository = if repository.is_empty() {
                if computer::elsewhere().is_some() {
                    return Err(
                        "on another computer, the name of the repository is needed".to_owned()
                    );
                }
                absolute(None)?
            } else {
                repository
            };
            let client = connect()?;
            let overview = client.read_overview(&repository).map_err(|error| {
                if error.is_unsupported() && computer::elsewhere().is_none() {
                    "the daemon that runs is older than this program and does not know of \
                     projects: `gypaete daemon restart` replaces it, and its sessions keep running"
                        .to_owned()
                } else {
                    explain(error)
                }
            })?;
            let sessions = client.list_sessions().map_err(explain)?;
            let home = std::env::var("HOME").unwrap_or_default();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |now| now.as_secs().cast_signed());
            print(project::in_words(&overview, &sessions, &home, now).trim_end());
        }
        Command::WorktreeList { repository } => {
            let client = connect()?;
            let worktrees = client.list_worktrees(&repository).map_err(explain)?;
            if worktrees.is_empty() {
                say("No repository.");
            } else {
                let sessions = client.list_sessions().map_err(explain)?;
                let home = std::env::var("HOME").unwrap_or_default();
                print(worktree_table(&worktrees, &sessions, &home).trim_end());
            }
        }
        Command::WorktreeRemove {
            repository,
            force,
            worktrees,
        } => {
            // Without a repository, the one this command is typed in.
            let repository = if repository.is_empty() {
                if computer::elsewhere().is_some() {
                    return Err("on another computer, --repository is needed".to_owned());
                }
                absolute(None)?
            } else {
                repository
            };
            let client = connect()?;
            return Ok(each(worktrees, |worktree| {
                client.remove_worktree(&repository, &worktree, force, &[], false)
            }));
        }
        Command::Elsewhere => {
            let here = proposing_session()?;
            let client = connect()?;
            let sessions = client.list_sessions().map_err(explain)?;
            let here = sessions.iter().find(|session| session.id == here);
            let here = here.filter(|here| !here.repository.is_empty());
            let here =
                here.ok_or("this is not typed in a session of a repository Gypaete knows")?;
            let worktrees = client.list_worktrees(&here.repository).map_err(explain)?;
            // Those that could be started from here.
            let path = std::env::var("PATH").unwrap_or_default();
            let agents = client.list_agents(&path).map_err(explain)?;
            let program = std::env::args().next().unwrap_or_default();
            print(&elsewhere::told(
                here, &sessions, &worktrees, &agents, &program,
            ));
        }
        Command::Propose {
            destination,
            topic,
            beside,
            now,
            choice,
            summary,
        } => {
            let session = proposing_session()?;
            if io::stdin().is_terminal() {
                return Err(
                    "what the other agent is asked is expected on the standard input".to_owned(),
                );
            }
            let message = read_message()?;
            let client = connect()?;
            let (name, worktree) = match destination {
                Destination::Session(to) => {
                    client
                        .hand_over(&session, &SessionId::new(to), &summary, &message, now)
                        .map_err(explain)?;
                    if now {
                        print(
                            "Handed over: Gypaete gives it to that agent after the step it is at, \
                             or at once when it is at rest, and shows the user what becomes of it. \
                             Tell them in one line which agent it went to and why it could not \
                             wait, and go on with the work here.",
                        );
                        return Ok(ExitCode::SUCCESS);
                    }
                    print(
                        "Handed over: Gypaete gives it to that agent once it is at rest, and \
                         shows the user what becomes of it. Tell them in one line which agent it \
                         went to, and go on with the work here.",
                    );
                    return Ok(ExitCode::SUCCESS);
                }
                Destination::Worktree(worktree) => (String::new(), worktree),
                Destination::New(name) => (name, String::new()),
            };
            let proposal = Proposal {
                name,
                summary,
                message,
                agent: choice.agent,
                model: choice.model,
                effort: choice.effort,
                worktree,
                topic,
                beside,
                ..Proposal::default()
            };
            client.propose(&session, proposal).map_err(explain)?;
            let sessions = client.list_sessions().map_err(explain)?;
            let is_told = sessions
                .iter()
                .find(|known| known.id == session)
                .and_then(|known| Agent::from_name(&known.agent))
                .is_some_and(Agent::takes_messages);
            // An agent reads it, and must not wait for the answer.
            print(proposed(is_told));
        }
        Command::AskHelp => print(ask::HELP.trim_end()),
        Command::Ask {
            title,
            document,
            replaces,
        } => {
            let session = proposing_session()?;
            if io::stdin().is_terminal() {
                return Err(
                    "what is asked is expected on the standard input; ask --help says how"
                        .to_owned(),
                );
            }
            let mut ask = ask::parse(&title, &read_message()?)?;
            ask.document = document.as_deref().map(read_document).transpose()?;
            ask.replaces = replaces;
            let client = connect()?;
            let number = client.ask(&session, ask).map_err(explain)?;
            let sessions = client.list_sessions().map_err(explain)?;
            let is_told = sessions
                .iter()
                .find(|known| known.id == session)
                .and_then(|known| Agent::from_name(&known.agent))
                .is_some_and(Agent::takes_messages);
            // What else it asked, for it to see what this one makes out of
            // date. Without the list it is told the rest all the same.
            let others: Vec<(u64, String)> = client
                .list_questions()
                .map(|list| list.questions)
                .unwrap_or_default()
                .into_iter()
                .filter(|question| {
                    question.is_open()
                        && question.id != number
                        && question.session.as_ref() == Some(&session)
                })
                .map(|question| (question.id, question.title))
                .collect();
            let program = std::env::args().next().unwrap_or_default();
            let again = format!("{} ask", gypaete_agents::shell_word(&program));
            print(&ask::taken(number, is_told, &again, &others));
        }
        Command::Withdraw { id, reason } => {
            let session = proposing_session()?;
            connect()?
                .withdraw_question(&session, id, &reason)
                .map_err(explain)?;
            print(
                "Taken back. The user no longer has it to answer, and reads why where it was. \
                 Do not tell them again in your text.",
            );
        }
        Command::Answered { id, answer } => {
            let session = proposing_session()?;
            connect()?
                .answered_in_terminal(&session, id, &answer)
                .map_err(explain)?;
            print("Noted. It does not wait for the user any more.");
        }
        Command::Follow(point) => {
            let session = proposing_session()?;
            connect()?
                .follow(Some(session), "", &point)
                .map_err(explain)?;
            print("Noted. The user finds it in Gypaete, among what waits for them.");
        }
        Command::TellHelp => print(tell::HELP.trim_end()),
        Command::Tell(title) => {
            let session = proposing_session()?;
            if io::stdin().is_terminal() {
                return Err(
                    "the explanation is expected on the standard input; tell --help says how"
                        .to_owned(),
                );
            }
            let told = gypaete_client::Tell {
                title,
                text: read_message()?,
            };
            let number = connect()?.tell(&session, told).map_err(explain)?;
            print(&tell::taken(number));
        }
        Command::Ready {
            directory,
            undo,
            summary,
            answers,
        } => {
            let directory = absolute(directory.as_deref())?;
            let client = connect()?;
            if undo {
                client.unmark_ready(&directory).map_err(explain)?;
                print("Not ready to be merged any more.");
            } else {
                // The window leads the user to what the agent says there.
                let session = std::env::var(SESSION_VARIABLE).ok();
                let session = session.filter(|id| !id.is_empty()).map(SessionId::new);
                let answers = answers
                    .into_iter()
                    .map(|(number, answer)| PointAnswer { number, answer })
                    .collect();
                let card = read_card()?;
                let ready = client
                    .mark_ready_with(&directory, &summary, session, answers, card)
                    .map_err(explain)?;
                print(&ready_in_words(&ready));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// How long the card of `gypaete ready` is waited for, on a standard input
/// that is not a terminal and that nobody closes.
const CARD_WAIT: Duration = Duration::from_secs(5);

/// The card given with `gypaete ready` on the standard input, if one is.
/// A terminal gives none; an input that stays open without a word gives
/// none either, once a while has gone by.
fn read_card() -> Result<Card, String> {
    if io::stdin().is_terminal() {
        return Ok(Card::default());
    }
    let (read, given) = mpsc::channel();
    // It is left behind if nothing comes: the program ends anyway.
    let _ = std::thread::Builder::new()
        .name("gypaete-card".to_owned())
        .spawn(move || {
            let _ = read.send(read_message());
        });
    let text = match given.recv_timeout(CARD_WAIT) {
        Ok(text) => text?,
        Err(_) => return Ok(Card::default()),
    };
    card::parse(&text).map_err(|why| {
        format!("the card is not taken: {why}. Nothing was said: say it again as ready --help says")
    })
}
/// What is given on the standard input, for another agent or for the user.
fn read_message() -> Result<String, String> {
    let mut message = String::new();
    io::stdin()
        .lock()
        .take(MESSAGE_INPUT_BYTES)
        .read_to_string(&mut message)
        .map_err(|error| format!("cannot read the standard input: {error}"))?;
    Ok(message)
}

/// A document that goes with a question. No more of it is read than the
/// daemon takes, which says when it is too long.
fn read_document(path: &std::path::Path) -> Result<Document, String> {
    let cannot = |error| format!("cannot read {}: {error}", path.display());
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(cannot)?
        .take(MESSAGE_INPUT_BYTES)
        .read_to_string(&mut text)
        .map_err(cannot)?;
    let name = path.file_name().unwrap_or(path.as_os_str());
    // Where it is, for the daemon to tell when it changes.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    Ok(Document {
        name: name.to_string_lossy().into_owned(),
        text,
        path: path.to_string_lossy().into_owned(),
    })
}

/// The session this is typed in, for its agent to pass something on.
fn proposing_session() -> Result<SessionId, String> {
    let session = std::env::var(SESSION_VARIABLE).unwrap_or_default();
    if session.is_empty() {
        return Err(format!(
            "this is for the agent of a session to type: {SESSION_VARIABLE} is not set"
        ));
    }
    Ok(SessionId::new(session))
}

/// What was just said to be ready, and what happens next: an agent reads
/// it, and must not take it for a request to merge.
fn ready_in_words(ready: &Comparison) -> String {
    // On no branch: where worktrees that are merged at once are put together.
    if ready.branch.is_empty() {
        return "Gypaete runs the tests again now. The merge is left to it and to the user: end \
                your turn with what they have to know."
            .to_owned();
    }
    let base = if ready.base.is_empty() {
        "the main working tree"
    } else {
        &ready.base
    };
    let round = ready.review;
    let waits = still_asked(&ready.unanswered);
    let ready = format!(
        "{} is ready: {} to merge into {base}. The user merges it from the window of Gypaete, \
         which then removes the worktree: leave both to them.",
        ready.branch,
        commits(ready.ahead)
    );
    let told = match round {
        0 => ready,
        1 => format!(
            "{ready} Another agent reviews it now, in a tab of its own: end your turn with what \
             the user has to know. What it finds blocking comes to you as a message."
        ),
        round => format!(
            "{ready} Its reviewer reads it again now (review {round} of {}): end your turn.",
            review::MOST_ROUNDS
        ),
    };
    told + &waits
}

/// What an agent is told of its questions that still wait for the user, as it
/// says that its work is ready. It is not refused: what is ready may not
/// depend on them.
fn still_asked(questions: &[u64]) -> String {
    let which: Vec<String> = questions.iter().map(ToString::to_string).collect();
    let (which, they, them) = match &which[..] {
        [] => return String::new(),
        [one] => (format!("question {one}"), "it waits", "it"),
        [others @ .., last] => (
            format!("questions {} and {last}", others.join(", ")),
            "they wait",
            "them",
        ),
    };
    format!(
        " But the user has not answered your {which}: as long as {they}, the window says so \
         beside this worktree, and does not merge it by itself. If any of this work depends on \
         the answer, run `gypaete ready --undo`, and say that it is ready once you have it. If \
         you do not need the answer any more, take {them} back with `gypaete ask --withdraw \
         <number> \"<why>\"`."
    )
}

fn commits(count: u64) -> String {
    match count {
        1 => "1 commit".to_owned(),
        _ => format!("{count} commits"),
    }
}

/// Does the same thing to each of the things named on a command line. One
/// that fails is said, and does not stop the others.
fn each<T, E: std::error::Error>(
    things: Vec<T>,
    mut action: impl FnMut(T) -> Result<(), E>,
) -> ExitCode {
    let mut code = ExitCode::SUCCESS;
    for thing in things {
        if let Err(error) = action(thing) {
            say(&format!("gypaete: {}", explain(error)));
            code = ExitCode::FAILURE;
        }
    }
    code
}

/// A directory given on the command line, or the current one, as the
/// absolute path the daemon needs: it does not run where this command does.
fn absolute(directory: Option<&std::path::Path>) -> Result<String, String> {
    let directory = match directory {
        Some(directory) => std::path::absolute(directory),
        None => std::env::current_dir(),
    }
    .map_err(|error| format!("cannot tell which directory is meant: {error}"))?;
    directory
        .into_os_string()
        .into_string()
        .map_err(|directory| format!("{} is not valid Unicode", directory.display()))
}

/// A directory of another computer, given on the command line: as it is,
/// since what it means is there.
fn there(directory: Option<&std::path::Path>) -> Result<Option<String>, String> {
    let Some(directory) = directory else {
        return Ok(None);
    };
    if !directory.is_absolute() {
        return Err(format!(
            "{} is a directory of this computer: on another one, its whole path is needed",
            directory.display()
        ));
    }
    directory
        .to_str()
        .map(|directory| Some(directory.to_owned()))
        .ok_or_else(|| format!("{} is not valid Unicode", directory.display()))
}

/// Writes a line for the user. A closed standard output, as when the
/// reader of a pipe has left, is not worth a panic.
fn print(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// Writes a line that is not a result: an error, or a remark.
fn say(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

pub(crate) fn explain(error: impl std::error::Error) -> String {
    Report(&error).to_string()
}

/// Connects to the daemon, starting it if none is running.
fn connect() -> Result<Client, String> {
    if let Some(name) = computer::elsewhere() {
        return computer::connect(name);
    }
    Client::connect_or_start(
        &RuntimeDir::from_env(),
        &daemon_program(),
        &SOFTWARE,
        |_| {},
    )
    .map_err(explain)
}

/// Asks the daemon to stop, and returns once it has hung up: it then takes
/// no client in any more, and whoever asks for a daemon starts the next
/// one. `false` when no daemon was running.
fn stop_daemon(directory: &RuntimeDir) -> Result<bool, String> {
    let (hung_up, gone) = mpsc::channel();
    let on_event = move |event| {
        if event == ClientEvent::Disconnected {
            let _ = hung_up.send(());
        }
    };
    let client = match Client::connect(&directory.daemon_socket(), &SOFTWARE, on_event) {
        Ok(client) => client,
        Err(error) if error.is_not_running() => return Ok(false),
        Err(error) => return Err(explain(error)),
    };
    client.stop_daemon().map_err(|error| {
        if error.is_unsupported() {
            too_old_to_stop(directory)
        } else {
            explain(error)
        }
    })?;
    match gone.recv_timeout(STOP_PATIENCE) {
        Ok(()) => Ok(true),
        Err(_) => Err(format!(
            "{} agreed to stop and has not hung up",
            client.daemon()
        )),
    }
}

/// Why a daemon that does not know the request to stop did not: it is older
/// than the request, and what is left is to end its process.
fn too_old_to_stop(directory: &RuntimeDir) -> String {
    let how = match directory.daemon_pid() {
        Some(pid) => format!("`kill {pid}`"),
        None => format!("the identifier in {}", directory.daemon_lock().display()),
    };
    format!(
        "the daemon is too old to be asked to stop. End its process with {how}: its sessions \
         keep running, and the next command starts a daemon that finds them"
    )
}

/// Runs the daemon until it is asked to stop, or killed. Whoever started
/// it reads one line on its standard output, which says that a daemon is
/// ready: this one, or the one that was there before.
///
/// With `replace` it takes the place of the daemon that runs, which it asks
/// to stop. If that one does not stop, the line says why no daemon of this
/// program is ready: [`TOO_OLD_LINE`], or the reason in words.
fn daemon(replace: bool) -> Result<ExitCode, String> {
    let program = std::env::current_exe()
        .map_err(|error| format!("cannot tell where this program is: {error}"))?;
    let directory = RuntimeDir::from_env();
    let own = program.clone();
    let config = DaemonConfig {
        runtime_dir: directory.clone(),
        launcher: Arc::new(ProcessLauncher {
            program: program.clone(),
        }),
        leaks: LeakTools::from_env(&program),
        program,
        git: Arc::new(GitCli::default()),
        forge: Arc::new(GhCli::default()),
        data_dir: gypaete_daemon::data_dir_from_env(),
        others: Some(Arc::new(others::ThroughTheLink {
            directory: directory.clone(),
            program: own,
        })),
        programs: None,
    };
    let started = if replace {
        Daemon::replace(config)
    } else {
        Daemon::start(config)
    };
    match started {
        Ok(daemon) => {
            // Told to terminate, as when the machine shuts down, the
            // daemon stops as when it is asked to: what it keeps of its
            // sessions is written first, and the sessions are not its to
            // end.
            let stopper = daemon.stopper();
            if let Err(error) = tty::on_termination(move || stopper.stop()) {
                log::warn!("cannot listen to signals: {error}");
            }
            print(READY_LINE);
            daemon.wait();
        }
        Err(DaemonError::AlreadyRunning) => {
            print(READY_LINE);
            say("gypaete: a daemon is already running");
        }
        Err(DaemonError::TooOldToStop) => {
            print(TOO_OLD_LINE);
            return Err(too_old_to_stop(&directory));
        }
        Err(error) => {
            let reason = explain(error);
            if replace {
                print(&reason.replace('\n', " "));
            }
            return Err(reason);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs the host of one session until the session is closed. The daemon
/// that started it reads one line on its standard output: that the host is
/// ready, or why it cannot be.
fn host(args: Vec<OsString>) -> Result<ExitCode, String> {
    let served = HostConfig::from_args(args).and_then(|mut config| {
        // Which build this host is, for its session to tell: it stays that
        // build until the session ends, whatever daemon serves it by then.
        config.build = std::env::current_exe()
            .ok()
            .and_then(|program| build_of(&program))
            .unwrap_or_default();
        let ready = |ender: gypaete_host::Ender| {
            // Told to terminate, as when the machine shuts down or the
            // user logs out, the host keeps what its terminal shows and
            // ends: the session is then found stopped, as it was. Without
            // this it would only be cut off.
            if let Err(error) = tty::on_termination(move || ender.end()) {
                log::warn!("cannot listen to signals: {error}");
            }
            print(READY_LINE);
        };
        gypaete_host::serve(config, ready).map_err(explain)
    });
    match served {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(reason) => {
            print(&reason.replace('\n', " "));
            Err(reason)
        }
    }
}

/// What an agent is told once what it proposes is taken in. `is_told` when
/// it can be told that the user dismissed it.
fn proposed(is_told: bool) -> &'static str {
    if is_told {
        "Proposed to the user, who starts it from the window of Gypaete or not: leave it to \
         them, and go on with the work here. If they dismiss it, a message tells you so, with \
         their reason when they give one: there is nothing to do then but keep it in mind."
    } else {
        "Proposed to the user, who starts it from the window of Gypaete or not: leave it to \
         them, and go on with the work here."
    }
}

/// Reports what an agent says to one of its hooks.
///
/// The agent waits for the hook, and takes what it prints and how it ends
/// for an answer: nothing is printed on the standard output but what an
/// agent that starts in a repository is told, and the hook always succeeds.
/// Why a report could not be made is only logged, and at a level that is
/// silent unless asked for.
fn hook(args: &[OsString]) -> ExitCode {
    match report(args) {
        Ok(()) => {}
        Err(Unreported::Misused(reason)) => log::warn!("hook: {reason}"),
        Err(Unreported::Failed(reason)) => log::debug!("hook: {reason}"),
    }
    ExitCode::SUCCESS
}

/// Why a hook reported nothing.
enum Unreported {
    /// The hook was not run the way an agent started by Gypaete runs it.
    Misused(String),
    Failed(String),
}

/// Whether this runs in a session that was started in a worktree, and not
/// in the main working tree of a repository. `None` outside of any.
fn is_in_a_worktree() -> Option<bool> {
    let of = |name| std::env::var_os(name).filter(|path| !path.is_empty());
    // A reviewer is told what it is to do in its first request, and is
    // not the agent of its worktree.
    if of(REVIEWER_VARIABLE).is_some() {
        return None;
    }
    let (repository, worktree) = (of(REPOSITORY_VARIABLE)?, of(WORKTREE_VARIABLE)?);
    // Where worktrees are put together is not one to prepare for a merge:
    // the agent that repairs there was told what to do.
    let is_apart = std::path::Path::new(&worktree).ends_with(MERGING_FOLDER);
    Some(repository != worktree && !is_apart)
}

/// Whether the working tree this session is in has topics.
fn has_topics() -> bool {
    std::env::var_os(WORKTREE_VARIABLE).is_some_and(|top| {
        let topics = gypaete_topics::Topics::of(std::path::Path::new(&top));
        topics.names().is_ok_and(|names| !names.is_empty())
    })
}

fn report(args: &[OsString]) -> Result<(), Unreported> {
    let [agent] = args else {
        return Err(Unreported::Misused(
            "the name of an agent is expected".to_owned(),
        ));
    };
    let agent = agent.to_str().and_then(Agent::from_name).ok_or_else(|| {
        Unreported::Misused(format!(
            "{} is not an agent this program knows",
            agent.display()
        ))
    })?;
    // Outside a session there is nobody to report to.
    let session = std::env::var(SESSION_VARIABLE)
        .map_err(|_| Unreported::Failed(format!("{SESSION_VARIABLE} is not set")))?;

    let said = what_the_agent_says().map_err(Unreported::Failed)?;
    if let Ok(program) = std::env::current_exe()
        && let Some(told) = agent.told_at_start(&said, &program, is_in_a_worktree(), has_topics)
    {
        print(&told);
    }
    // Most of what an agent says is not about its status.
    let Some(event) = agent.event(&said) else {
        return Ok(());
    };
    // What the daemon kept for the next turn is given with it, and what it
    // finds out as a turn ends with that end. What cannot wait for it is given
    // after a step.
    let takes_note = match event.kind {
        AgentEventKind::TurnStarted => agent.told_at_turn("").is_some(),
        AgentEventKind::TurnEnded => agent.told_at_end(&said, "").is_some(),
        AgentEventKind::Unblocked => agent.told_at_step(&said, "").is_some(),
        _ => false,
    };
    let kind = event.kind;
    let note = gypaete_client::report_with_note(
        &RuntimeDir::from_env().daemon_socket(),
        &SOFTWARE,
        &SessionId::new(session),
        event,
        takes_note,
        HOOK_PATIENCE,
    )
    .map_err(|error| Unreported::Failed(explain(error)))?;
    let told = note.and_then(|note| match kind {
        AgentEventKind::TurnEnded => agent.told_at_end(&said, &note),
        AgentEventKind::Unblocked => agent.told_at_step(&said, &note),
        _ => agent.told_at_turn(&note),
    });
    if let Some(told) = told {
        print(&told);
    }
    Ok(())
}

/// Shows the status line of an agent (ADR 0048): reports what the agent
/// says there of the limits of its account, and runs the status line the
/// user had, given after `--then`, which is given what the agent said and
/// whose output and exit are this one's. Without it nothing is shown. A
/// report that cannot be made is only logged, as for a hook.
fn status_line(args: Vec<OsString>) -> ExitCode {
    let (agent, theirs) = match args.as_slice() {
        [agent] => (agent, None),
        [agent, then, command] if then == "--then" => (agent, Some(command)),
        _ => {
            log::warn!("status-line: the name of an agent is expected, then --then and a command");
            return ExitCode::SUCCESS;
        }
    };
    let said = what_the_agent_says().unwrap_or_else(|reason| {
        log::debug!("status-line: {reason}");
        Vec::new()
    });
    // Theirs is shown while the report is made.
    let shown = theirs.map(|command| show_their_status_line(command, &said));
    let report = || {
        let agent = agent
            .to_str()
            .and_then(Agent::from_name)
            .ok_or("the agent is not one this program knows")?;
        let session = std::env::var(SESSION_VARIABLE)
            .map_err(|_| format!("{SESSION_VARIABLE} is not set"))?;
        let Some(usage) = agent.usage(&said) else {
            return Ok(());
        };
        gypaete_client::report_usage(
            &RuntimeDir::from_env().daemon_socket(),
            &SOFTWARE,
            &SessionId::new(session),
            usage,
            HOOK_PATIENCE,
        )
        .map_err(explain)
    };
    if let Err(reason) = report() {
        log::debug!("status-line: {reason}");
    }
    match shown {
        None => ExitCode::SUCCESS,
        Some(Ok(mut child)) => match child.wait() {
            Ok(status) => status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .map_or(ExitCode::FAILURE, ExitCode::from),
            Err(error) => {
                log::warn!("status-line: {error}");
                ExitCode::FAILURE
            }
        },
        Some(Err(error)) => {
            log::warn!("status-line: cannot run the status line of the user: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Starts the status line of the user on what the agent said, as the agent
/// would have: by the shell, with what it prints going where this
/// program's goes.
fn show_their_status_line(command: &OsString, said: &[u8]) -> io::Result<std::process::Child> {
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        let said = said.to_vec();
        // A command that reads nothing does not hold this one up.
        std::thread::spawn(move || {
            let _ = input.write_all(&said);
        });
    }
    Ok(child)
}

/// What the agent that runs a hook gives it.
fn what_the_agent_says() -> Result<Vec<u8>, String> {
    let mut said = Vec::new();
    io::stdin()
        .lock()
        .take(HOOK_INPUT_BYTES)
        .read_to_end(&mut said)
        .map_err(|error| format!("cannot read the standard input: {error}"))?;
    Ok(said)
}

/// Keeps the environment of an agent like that of its project. As for the
/// other hooks, whatever happens the agent goes on.
fn keep_environment(args: Vec<OsString>) -> ExitCode {
    let kept = || {
        let [agent, directory, script] = <[OsString; 3]>::try_from(args)
            .map_err(|_| "an agent, a directory and a file are expected".to_owned())?;
        let agent = agent
            .to_str()
            .and_then(Agent::from_name)
            .ok_or("the agent is not one this program knows")?;
        let said = what_the_agent_says()?;
        let Some(event) = agent.environment_event(&said) else {
            return Ok(());
        };
        let preamble = agent.preamble_variable().and_then(std::env::var_os);
        let kept = Kept::new(directory.into(), script.into());
        let (watch, words) = kept.follow(&event, preamble.as_deref())?;
        if let Some(answer) = agent.environment_answer(&said, &watch, words.as_deref()) {
            print(&answer);
        }
        Ok::<(), String>(())
    };
    if let Err(reason) = kept() {
        log::warn!("keep-environment: {reason}");
    }
    ExitCode::SUCCESS
}

fn create(client: &Client, new: New) -> Result<ExitCode, String> {
    if !new.detached && !tty::is_interactive() {
        return Err("attaching needs a terminal on standard input and output; \
             --detached starts the session without attaching"
            .to_owned());
    }
    let cwd = match computer::elsewhere() {
        // The home directory there, by default.
        Some(_) => there(new.cwd.as_deref())?.unwrap_or_default(),
        None => absolute(new.cwd.as_deref())?,
    };
    let (size, cell_pixels) = tty::size().unwrap_or_default();

    let mut program = new.program.into_iter();
    let session = client
        .create_session(CreateSession {
            program: program.next().unwrap_or_default(),
            args: program.collect(),
            cwd,
            env: own_env(),
            size,
            cell_pixels,
            name: new.name,
            agent: new.agent,
            conversation: new.conversation,
            // The repository, when none is named, is the one of `cwd`.
            worktree: new.worktree.map(|branch| InWorktree {
                repository: new.repository,
                branch,
                base: new.base,
            }),
            ..CreateSession::default()
        })
        .map_err(|error| {
            let untrusted = matches!(&error, ClientError::Refused(refusal)
                if refusal.code == ErrorCode::NotTrusted);
            let mut why = explain(error);
            if untrusted {
                why.push_str(
                    "; an agent without its terminal does not ask: start one there from the \
                     window, which does, or without --conversation",
                );
            }
            why
        })?;

    if new.detached {
        print(session.id.as_str());
        Ok(ExitCode::SUCCESS)
    } else {
        attach_to(client, &session.id)
    }
}

/// The variables of this command. A program it starts runs as if started
/// here: with the variables of the shell this command was typed in, not
/// those of the daemon.
fn own_env() -> Vec<(String, String)> {
    // Those of this computer are not sent to another one, whose daemon
    // would not take them (ADR 0050).
    if computer::elsewhere().is_some() {
        return Vec::new();
    }
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Starts a session again if it is stopped, in the terminal this command
/// is typed in and with its variables, for it to be attached to next.
fn start_if_stopped(client: &Client, session: &SessionId) -> Result<(), String> {
    // Asked first: a daemon from before sessions were kept lists none
    // that is stopped, and is then asked nothing it does not know.
    let sessions = client.list_sessions().map_err(explain)?;
    let stopped = sessions
        .iter()
        .any(|listed| listed.id == *session && listed.stopped);
    if !stopped {
        return Ok(());
    }
    // Not started to be left alone: without a terminal nothing attaches.
    if !tty::is_interactive() {
        return Err("attaching needs a terminal on standard input and output".to_owned());
    }
    let (size, cell_pixels) = tty::size().unwrap_or_default();
    let start = StartSession {
        env: own_env(),
        size,
        cell_pixels,
        ..StartSession::default()
    };
    client
        .start_session(session, start)
        .map(drop)
        .map_err(explain)
}

fn attach_to(client: &Client, session: &SessionId) -> Result<ExitCode, String> {
    match attach::attach(client, session)? {
        Ending::Detached => say(&format!("[detached from session {session}]")),
        Ending::Stopped => say(&format!(
            "[session {session} was stopped; `gypaete attach {session}` starts it again]"
        )),
        Ending::Exited(exit) => say(&format!(
            "[session {session}: {}; `gypaete close {session}` forgets it]",
            attach::describe_exit(exit)
        )),
        Ending::Closed => say(&format!("[session {session} was closed]")),
        Ending::Disconnected => {
            return Err(format!(
                "the connection to the daemon was lost; session {session} may still be running"
            ));
        }
        Ending::Terminated => return Ok(ExitCode::FAILURE),
    }
    Ok(ExitCode::SUCCESS)
}

/// What to say of the sessions whose host is another build than the
/// daemon: what was changed in the host since they were started is not in
/// them. `None` when there is none to name. A session whose program has
/// ended has nothing left to gain from another host.
fn other_hosts(sessions: &[SessionInfo]) -> Option<String> {
    let others: Vec<String> = sessions
        .iter()
        .filter(|session| session.exit.is_none() && session.host_is_another_build)
        .map(|session| session.id.to_string())
        .collect();
    let (which, what) = match others.as_slice() {
        [] => return None,
        [one] => (
            format!("session {one} runs in a host"),
            "keeps it until it ends",
        ),
        [first @ .., last] => (
            format!("sessions {} and {last} run in hosts", first.join(", ")),
            "keep them until they end",
        ),
    };
    Some(format!(
        "note: {which} of another build of gypaete than the daemon, and {what}"
    ))
}

/// The sessions, one per line, in columns. The last column, what the agents
/// say with their status, is only there when one of them says something.
fn table(sessions: &[SessionInfo], home: &str) -> String {
    let mut rows = vec![["ID", "STATE", "NAME", "COMMAND", "WHERE", "STATUS"].map(str::to_owned)];
    rows.extend(sessions.iter().map(|session| {
        let state = match (session.exit, session.status) {
            // Nothing runs in it: it is started again when attached to.
            _ if session.stopped => "stopped".to_owned(),
            (None, Status::None) => "running".to_owned(),
            // What the agent says of itself tells more than that it runs.
            (None, status) => status.as_str().to_owned(),
            (Some(exit), _) => match exit.code {
                Some(code) => format!("exited {code}"),
                None => "exited".to_owned(),
            },
        };
        // What the user called it, else what the program calls itself.
        let name = [&session.name, &session.title]
            .into_iter()
            .find(|name| !name.is_empty())
            .map_or("-", String::as_str);
        let mut command = session.program.clone();
        for arg in &session.args {
            command.push(' ');
            command.push_str(arg);
        }
        [
            session.id.to_string(),
            state,
            shorten(name, 32),
            shorten(&command, 40),
            place(session, home),
            shorten(&session.status_detail, 60),
        ]
    }));

    if rows[1..].iter().any(|row| !row[5].is_empty()) {
        columns(&rows)
    } else {
        let rows: Vec<[String; 5]> = rows
            .into_iter()
            .map(|[id, state, name, command, directory, _]| [id, state, name, command, directory])
            .collect();
        columns(&rows)
    }
}

/// Where a session was started: its worktree, for one that was started in
/// a repository the daemon knows, and its directory otherwise.
fn place(session: &SessionInfo, home: &str) -> String {
    if session.repository.is_empty() {
        tilde(&session.cwd, home)
    } else if session.worktree.is_empty() {
        session.repository.clone()
    } else {
        format!("{}/{}", session.repository, session.worktree)
    }
}

/// The worktrees, one per line, with the sessions that were started in
/// each. The last column, what is ready to be merged or was left there, is
/// only there when it says something.
fn worktree_table(worktrees: &[WorktreeInfo], sessions: &[SessionInfo], home: &str) -> String {
    let or_dash = |text: &str| {
        if text.is_empty() {
            "-".to_owned()
        } else {
            text.to_owned()
        }
    };
    let mut rows = vec![
        [
            "REPOSITORY",
            "WORKTREE",
            "BRANCH",
            "SESSIONS",
            "DIRECTORY",
            "READY",
        ]
        .map(str::to_owned),
    ];
    rows.extend(worktrees.iter().map(|worktree| {
        let there: Vec<&str> = sessions
            .iter()
            .filter(|session| {
                session.repository == worktree.repository && session.worktree == worktree.name
            })
            .map(|session| session.id.as_str())
            .collect();
        let mut directory = tilde(&worktree.path, home);
        // What makes a worktree unusual is said where its directory is.
        if worktree.missing {
            directory.push_str(" (missing)");
        } else if worktree.locked {
            directory.push_str(" (locked)");
        }
        [
            worktree.repository.clone(),
            or_dash(&worktree.name),
            or_dash(&worktree.branch),
            or_dash(&there.join(", ")),
            directory,
            worktree
                .together
                .as_ref()
                .map(together_in_words)
                .or_else(|| worktree.update.as_ref().and_then(update_in_words))
                .or_else(|| worktree.readiness.as_ref().map(readiness_in_words))
                .or_else(|| remains_in_words(worktree.remains.as_ref()?, &there))
                .or_else(|| parted_in_words(&worktree.mains))
                .unwrap_or_default(),
        ]
    }));
    if rows[1..].iter().any(|[.., state]| !state.is_empty()) {
        columns(&rows)
    } else {
        let rows: Vec<[String; 5]> = rows
            .into_iter()
            .map(|[repository, worktree, branch, sessions, directory, _]| {
                [repository, worktree, branch, sessions, directory]
            })
            .collect();
        columns(&rows)
    }
}

/// How far the worktrees are that are put together there.
fn together_in_words(together: &Together) -> String {
    let base = &together.base;
    let names: Vec<&str> = together
        .members
        .iter()
        .map(|member| member.name.as_str())
        .collect();
    let step = match &together.step {
        TogetherStep::Unknown => return format!("merging {} into {base}", names.join(", ")),
        TogetherStep::Testing => "running the tests".to_owned(),
        TogetherStep::Merging => "the tests passed".to_owned(),
        TogetherStep::Failed(why) => format!("the tests failed, {why}"),
        TogetherStep::Repairing => "an agent repairs".to_owned(),
        TogetherStep::Reviewing => "what was repaired is being reviewed".to_owned(),
        TogetherStep::Passed(_) => "the tests pass, and it waits for you".to_owned(),
        TogetherStep::Stopped(why) => format!("stopped, {why}"),
    };
    format!("merging {} into {base}: {step}", names.join(", "))
}

/// Where a worktree is in the line of those that a merge made late.
fn update_in_words(update: &Update) -> Option<String> {
    Some(match &update.step {
        UpdateStep::After(branch) => format!("to update after {branch}"),
        UpdateStep::Held(why) => format!("to update: {why}"),
        UpdateStep::Asked => "being updated by its agent".to_owned(),
        UpdateStep::Blocked(why) => format!("not updated: {why}"),
        UpdateStep::Kept(why) => format!("not merged with the others: {why}"),
        UpdateStep::Unknown => return None,
    })
}

/// The paired computers whose main branch parted from the one here, for the
/// main working tree.
fn parted_in_words(mains: &[OtherMain]) -> Option<String> {
    let parted: Vec<String> = mains
        .iter()
        .filter(|other| other.has_parted())
        .map(|other| {
            format!(
                "parted: {} here, {} on {}",
                other.ahead, other.behind, other.computer
            )
        })
        .collect();
    (!parted.is_empty()).then(|| parted.join(", "))
}

/// What is left in a worktree that nobody said to be ready: nothing while
/// somebody may be at work there, unless its work is merged.
fn remains_in_words(remains: &Remains, sessions: &[&str]) -> Option<String> {
    let is_ours = |id: &SessionId| sessions.contains(&id.as_str());
    let others: Vec<&str> = remains
        .programs
        .iter()
        .filter(|program| !program.session.as_ref().is_some_and(is_ours))
        .map(|program| program.name.as_str())
        .collect();
    if remains.is_finished() {
        return Some(match others[..] {
            [] if remains.lately => "merged, changed a moment ago".to_owned(),
            [] => "merged".to_owned(),
            _ => format!("merged, still in use by {}", others.join(", ")),
        });
    }
    if remains.lately || !others.is_empty() || !sessions.is_empty() {
        return None;
    }
    let files = match remains.files {
        1 => "1 file not committed".to_owned(),
        files => format!("{files} files not committed"),
    };
    Some(match (remains.commits, remains.files) {
        (_, 0) => format!("left unfinished: {}", commits(remains.commits)),
        (0, _) => format!("left unfinished: {files}"),
        _ => format!("left unfinished: {}, {files}", commits(remains.commits)),
    })
}

fn readiness_in_words(readiness: &Readiness) -> String {
    let mut words = if readiness.is_merged() {
        "merged".to_owned()
    } else if readiness.is_up_to_date() {
        commits(readiness.ahead)
    } else if readiness.is_ready() {
        // Main moved on, and what it has goes with it: they are tested
        // together when it is merged.
        format!(
            "{}, {} behind without a conflict",
            commits(readiness.ahead),
            readiness.behind
        )
    } else {
        return format!("no more: {} behind", commits(readiness.behind));
    };
    if !readiness.summary.is_empty() {
        words.push_str(": ");
        words.push_str(&shorten(&readiness.summary, 60));
    }
    words
}

/// Rows of cells as lines of text, each column as wide as its widest cell.
fn columns<const N: usize>(rows: &[[String; N]]) -> String {
    let widths: Vec<usize> = (0..N.saturating_sub(1))
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut table = String::new();
    for row in rows {
        for (cell, width) in row.iter().zip(&widths) {
            let _ = write!(table, "{cell:width$}  ");
        }
        // The last column is not padded.
        if let Some(last) = row.last() {
            table.push_str(last);
        }
        table.truncate(table.trim_end_matches(' ').len());
        table.push('\n');
    }
    table
}

/// A path as a user writes it: with `~` for their home directory.
fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}

/// Runs the setup script of a repository in a worktree that was just
/// created, then becomes the program of the session.
///
/// It runs in the terminal of the session, so that what the script says is
/// seen as it happens and stays on the screen. A script that fails ends
/// the session with its own exit code: the program does not start in a
/// worktree that is not ready.
fn after_setup(args: Vec<OsString>) -> ExitCode {
    use std::os::unix::process::ExitStatusExt as _;

    let mut args = args.into_iter();
    let (Some(script), Some(separator)) = (args.next(), args.next()) else {
        say("gypaete: after-setup expects a script, --, then a program");
        return ExitCode::from(2);
    };
    if separator != "--" {
        say("gypaete: after-setup expects a script, --, then a program");
        return ExitCode::from(2);
    }
    let script = std::path::PathBuf::from(script);

    say(&format!(
        "[gypaete: setting up this worktree with {}]",
        script.display()
    ));
    // A Ctrl+C typed meanwhile is for the script, which runs in the same
    // terminal: whether it ends on it or cleans up first, this program is
    // still there to tell how it went. Should that fail, it ends with the
    // script, as it would have.
    let _ = tty::outlive_interrupts();
    // It is given the tools of the project, where the project says which.
    let mut environment = Environment::default();
    environment.load();
    let mut setup = std::process::Command::new(&script);
    environment.apply(&mut setup);
    setup.stdin(tty::only_if_typed());
    match setup.status() {
        Ok(status) if status.success() => {}
        Ok(status) => {
            // The way a shell tells a signal from an exit code.
            let code = status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal))
                .unwrap_or(1);
            say(&format!(
                "[gypaete: the setup script failed ({status}): nothing else was started. The \
                 worktree is there, as the script left it.]"
            ));
            note_failed_setup();
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
        Err(error) => {
            let hint = match error.kind() {
                io::ErrorKind::PermissionDenied => " (is it executable?)",
                _ => "",
            };
            say(&format!(
                "[gypaete: the setup script could not be run: {error}{hint}. Nothing else was \
                 started.]"
            ));
            note_failed_setup();
            return ExitCode::from(126);
        }
    }

    let code = become_program(args.next(), args, environment);
    note_failed_setup();
    code
}

/// Loads the environment of the project a session is in, then becomes its
/// program.
fn with_environment(args: Vec<OsString>) -> ExitCode {
    let mut args = args.into_iter();
    if args.next().is_none_or(|separator| separator != "--") {
        say("gypaete: with-environment expects --, then a program");
        return ExitCode::from(2);
    }
    // A Ctrl+C typed while it loads is for what loads it: the program is
    // started all the same.
    let _ = tty::outlive_interrupts();
    become_program(args.next(), args, Environment::default())
}

/// Makes this process the program of the session, in the environment of the
/// project. It only returns when it could not, with what a shell would end
/// with.
///
/// `environment` is what was loaded of it already. A shell is not given it:
/// it loads it by itself, and lets go of it when its user goes elsewhere.
fn become_program(
    program: Option<OsString>,
    args: impl Iterator<Item = OsString>,
    mut environment: Environment,
) -> ExitCode {
    use std::os::unix::process::CommandExt as _;

    let (name, error) = match program {
        Some(program) => {
            environment.load();
            let mut command = std::process::Command::new(&program);
            command.args(args);
            environment.apply(&mut command);
            (program, command.exec())
        }
        // No program: the shell of the user, started the way a terminal
        // starts it, as a login shell.
        None => {
            environment::allow_as_in_the_repository();
            let shell = std::env::var_os("SHELL")
                .filter(|shell| !shell.is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            let mut login = OsString::from("-");
            login.push(
                std::path::Path::new(&shell)
                    .file_name()
                    .unwrap_or(shell.as_os_str()),
            );
            let error = std::process::Command::new(&shell).arg0(login).exec();
            (shell, error)
        }
    };
    say(&format!(
        "gypaete: cannot start {}: {error}",
        name.display()
    ));
    ExitCode::from(match error.kind() {
        io::ErrorKind::NotFound => 127,
        _ => 126,
    })
}

/// Has the daemon know that what ended is not the program of the session,
/// which never ran: the session of a shell goes away with its shell, and
/// this one is to stay, for what was just said to be read.
fn note_failed_setup() {
    use std::os::unix::fs::DirBuilderExt as _;

    // Outside of a session, nobody is to know.
    let Some(session) = std::env::var_os(SESSION_VARIABLE).and_then(|id| id.into_string().ok())
    else {
        return;
    };
    let Some(file) = RuntimeDir::from_env().setup_failed(&SessionId::new(session)) else {
        return;
    };
    let noted = file.parent().map_or(Ok(()), |directory| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
    });
    if let Err(error) = noted.and_then(|()| std::fs::write(&file, "")) {
        say(&format!(
            "gypaete: cannot write {}: {error}",
            file.display()
        ));
    }
}

/// Asks, in the terminal of a session that was stopped and is started
/// again, whether its program is to run again, then becomes that program.
///
/// A program that is neither a shell nor an agent does again whatever it
/// did when it is run again: a build, a deployment. It is only run when
/// the user says so, below what the terminal showed when the session was
/// stopped, which is what they came to see.
fn run_again(args: Vec<OsString>) -> ExitCode {
    let mut args = args.into_iter();
    let (Some(separator), Some(program)) = (args.next(), args.next()) else {
        say("gypaete: run-again expects --, then a program");
        return ExitCode::from(2);
    };
    if separator != "--" {
        say("gypaete: run-again expects --, then a program");
        return ExitCode::from(2);
    }
    let args: Vec<OsString> = args.collect();

    let mut command = shown(&program);
    for arg in &args {
        command.push(' ');
        command.push_str(&shown(arg));
    }
    // On one line, whatever the arguments hold, and without what a
    // terminal would take as an order.
    let command = shorten(&command, 200);
    say(&format!(
        "[gypaete: this session was stopped. Press Enter to run again: {command}]"
    ));
    // A line, whatever it holds: the terminal gives it when Enter is
    // pressed. Without one, as on Ctrl+D, nothing is run.
    let mut line = String::new();
    if !matches!(io::stdin().read_line(&mut line), Ok(read) if read > 0) {
        say("[gypaete: nothing was run.]");
        return ExitCode::SUCCESS;
    }

    let _ = tty::outlive_interrupts();
    become_program(Some(program), args.into_iter(), Environment::default())
}

/// A word of a command line as it is shown to the user: quoted when it
/// would otherwise read as several words, or as none.
fn shown(word: &std::ffi::OsStr) -> String {
    let word = word.to_string_lossy();
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|ch| ch.is_alphanumeric() || "-_=+./:,@%".contains(ch));
    if plain {
        word.into_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Minimal logger, to standard error: for the daemon and the hosts, whose
/// warnings would otherwise be lost.
mod logger {
    use std::io::{self, Write as _};

    use log::{LevelFilter, Log, Metadata, Record};

    struct Stderr;

    impl Log for Stderr {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.level() <= log::max_level()
        }

        fn log(&self, record: &Record<'_>) {
            if self.enabled(record.metadata()) {
                // A host outlives the daemon whose log it writes to: failing
                // to log must not stop it.
                let _ = writeln!(
                    io::stderr().lock(),
                    "[{} {}] {}",
                    record.level().as_str().to_lowercase(),
                    record.target(),
                    record.args()
                );
            }
        }

        fn flush(&self) {}
    }

    /// Logs warnings and errors. `GYPAETE_LOG` selects another level: `off`,
    /// `error`, `warn`, `info`, `debug` or `trace`.
    pub(crate) fn init() {
        let level = std::env::var("GYPAETE_LOG")
            .ok()
            .and_then(|level| level.parse::<LevelFilter>().ok())
            .unwrap_or(LevelFilter::Warn);
        // Fails only if a logger is already installed, which nothing does.
        if log::set_logger(&Stderr).is_ok() {
            log::set_max_level(level);
        }
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Exit, ProgramThere, TogetherMember};
    use gypaete_term::GridSize;

    use super::*;

    pub(crate) fn session(id: &str, program: &str, cwd: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: program.to_owned(),
            args: Vec::new(),
            cwd: cwd.to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
            agent: String::new(),
            status: Status::None,
            status_detail: String::new(),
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
    fn the_sessions_kept_by_a_host_of_another_build_are_named() {
        let hosted = |id: &str, another: bool| SessionInfo {
            host_is_another_build: another,
            ..session(id, "cat", "/")
        };
        assert_eq!(other_hosts(&[hosted("1", false), hosted("2", false)]), None);
        assert_eq!(
            other_hosts(&[hosted("1", false), hosted("2", true)]).as_deref(),
            Some(
                "note: session 2 runs in a host of another build of gypaete than the daemon, \
                 and keeps it until it ends"
            )
        );
        assert_eq!(
            other_hosts(&[hosted("1", true), hosted("2", true), hosted("5", true)]).as_deref(),
            Some(
                "note: sessions 1, 2 and 5 run in hosts of another build of gypaete than the \
                 daemon, and keep them until they end"
            )
        );
        // A session whose program has ended is not worth starting again.
        let ended = SessionInfo {
            exit: Some(Exit { code: Some(0) }),
            ..hosted("3", true)
        };
        assert_eq!(other_hosts(&[ended]), None);
    }

    #[test]
    fn agents_are_listed_with_what_they_say() {
        let agent = |id: &str, status, detail: &str| SessionInfo {
            agent: "claude".to_owned(),
            status,
            status_detail: detail.to_owned(),
            ..session(id, "claude", "/home/me/code/api")
        };
        let sessions = [
            agent("1", Status::Idle, ""),
            agent("2", Status::Working, ""),
            agent("3", Status::Waiting, "Bash: Run the tests"),
            agent("4", Status::Done, "All 12 tests pass."),
            SessionInfo {
                exit: Some(Exit { code: Some(0) }),
                ..agent("5", Status::None, "")
            },
            session("6", "sh", "/home/me"),
        ];
        assert_eq!(
            table(&sessions, "/home/me"),
            "\
ID  STATE     NAME  COMMAND  WHERE       STATUS
1   idle      -     claude   ~/code/api
2   working   -     claude   ~/code/api
3   waiting   -     claude   ~/code/api  Bash: Run the tests
4   done      -     claude   ~/code/api  All 12 tests pass.
5   exited 0  -     claude   ~/code/api
6   running   -     sh       ~
"
        );
    }

    #[test]
    fn sessions_are_listed_in_columns() {
        let sessions = [
            SessionInfo {
                name: "api".to_owned(),
                args: vec!["--resume".to_owned()],
                ..session("1", "claude", "/home/me/code/api")
            },
            SessionInfo {
                title: "vim notes.md".to_owned(),
                exit: Some(Exit { code: Some(130) }),
                ..session("12", "sh", "/home/me")
            },
            SessionInfo {
                exit: Some(Exit { code: None }),
                ..session("13", "true", "/home/merlin")
            },
        ];
        assert_eq!(
            table(&sessions, "/home/me"),
            "\
ID  STATE       NAME          COMMAND          WHERE
1   running     api           claude --resume  ~/code/api
12  exited 130  vim notes.md  sh               ~
13  exited      -             true             /home/merlin
"
        );
    }

    #[test]
    fn a_session_in_a_repository_is_listed_by_its_worktree() {
        let sessions = [
            SessionInfo {
                repository: "gypaete".to_owned(),
                worktree: "fix-scroll".to_owned(),
                ..session(
                    "1",
                    "claude",
                    "/home/me/.local/share/gypaete/worktrees/gypaete/fix-scroll",
                )
            },
            SessionInfo {
                repository: "gypaete".to_owned(),
                ..session("2", "sh", "/home/me/Code/gypaete/docs")
            },
            session("3", "sh", "/home/me/Code/other"),
        ];
        assert_eq!(
            table(&sessions, "/home/me"),
            "\
ID  STATE    NAME  COMMAND  WHERE
1   running  -     claude   gypaete/fix-scroll
2   running  -     sh       gypaete
3   running  -     sh       ~/Code/other
"
        );
    }

    #[test]
    fn worktrees_are_listed_with_their_sessions() {
        let worktree = |repository: &str, name: &str, branch: &str, path: &str| WorktreeInfo {
            repository: repository.to_owned(),
            name: name.to_owned(),
            path: path.to_owned(),
            branch: branch.to_owned(),
            ..WorktreeInfo::default()
        };
        let worktrees = [
            worktree("gypaete", "", "main", "/home/me/Code/gypaete"),
            worktree(
                "gypaete",
                "fix-scroll",
                "fix/scroll",
                "/data/gypaete/fix-scroll",
            ),
            WorktreeInfo {
                locked: true,
                ..worktree("gypaete", "kept", "", "/mnt/disk/kept")
            },
            WorktreeInfo {
                missing: true,
                ..worktree("gone", "", "", "/home/me/Code/gone")
            },
        ];
        let in_worktree = |id: &str, repository: &str, worktree: &str| SessionInfo {
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
            ..session(id, "claude", "/somewhere")
        };
        let sessions = [
            in_worktree("1", "gypaete", "fix-scroll"),
            in_worktree("2", "gypaete", ""),
            in_worktree("4", "gypaete", "fix-scroll"),
            in_worktree("5", "other", "fix-scroll"),
            session("6", "sh", "/home/me/Code/gypaete"),
        ];
        assert_eq!(
            worktree_table(&worktrees, &sessions, "/home/me"),
            "\
REPOSITORY  WORKTREE    BRANCH      SESSIONS  DIRECTORY
gypaete     -           main        2         ~/Code/gypaete
gypaete     fix-scroll  fix/scroll  1, 4      /data/gypaete/fix-scroll
gypaete     kept        -           -         /mnt/disk/kept (locked)
gone        -           -           -         ~/Code/gone (missing)
"
        );
    }

    #[test]
    fn what_is_ready_to_be_merged_is_listed_when_something_is() {
        let worktree = |name: &str, readiness: Option<(u64, u64, &str)>| WorktreeInfo {
            repository: "app".to_owned(),
            name: name.to_owned(),
            path: format!("/data/{name}"),
            branch: name.to_owned(),
            readiness: readiness.map(|(ahead, behind, summary)| Readiness {
                summary: summary.to_owned(),
                ahead,
                behind,
                session: None,
                goes_with_main: name == "pika",
                in_the_way_of: None,
                review: None,
                card: Card::default(),
                pictures: None,
            }),
            ..WorktreeInfo::default()
        };
        let worktrees = [
            worktree("fix", Some((1, 0, "the wheel scrolls"))),
            worktree("tarn", Some((3, 0, ""))),
            worktree("ibex", Some((3, 2, "colors"))),
            worktree("lynx", Some((0, 2, "paws"))),
            worktree("pika", Some((2, 1, "trails"))),
            worktree("avens", None),
            WorktreeInfo {
                update: Some(Update {
                    step: UpdateStep::After("ibex".to_owned()),
                    session: None,
                }),
                ..worktree("wren", Some((1, 2, "")))
            },
        ];
        assert_eq!(
            worktree_table(&worktrees, &[], "/home/me"),
            "\
REPOSITORY  WORKTREE  BRANCH  SESSIONS  DIRECTORY    READY
app         fix       fix     -         /data/fix    1 commit: the wheel scrolls
app         tarn      tarn    -         /data/tarn   3 commits
app         ibex      ibex    -         /data/ibex   no more: 2 commits behind
app         lynx      lynx    -         /data/lynx   merged: paws
app         pika      pika    -         /data/pika   2 commits, 1 behind without a conflict: trails
app         avens     avens   -         /data/avens
app         wren      wren    -         /data/wren   to update after ibex
"
        );
    }

    #[test]
    fn being_ready_is_said_with_what_comes_next() {
        let mut ready = Comparison {
            branch: "fix".to_owned(),
            base: "main".to_owned(),
            ahead: 1,
            ..Comparison::default()
        };
        assert_eq!(
            ready_in_words(&ready),
            "fix is ready: 1 commit to merge into main. The user merges it from the window of \
             Gypaete, which then removes the worktree: leave both to them."
        );
        ready.base.clear();
        ready.ahead = 2;
        assert!(
            ready_in_words(&ready)
                .starts_with("fix is ready: 2 commits to merge into the main working tree. ")
        );
        assert!(!ready_in_words(&ready).contains("answer"));
        ready.unanswered = vec![27];
        let words = ready_in_words(&ready);
        assert!(words.starts_with("fix is ready: "), "{words}");
        assert!(words.contains("not answered your question 27:"), "{words}");
        assert!(words.contains("ready --undo"), "{words}");
        ready.unanswered = vec![27, 31, 32];
        let words = ready_in_words(&ready);
        assert!(words.contains("your questions 27, 31 and 32:"), "{words}");
    }

    #[test]
    fn worktrees_that_are_merged_at_once_say_how_far_they_are() {
        let told = |step| {
            let member = |name: &str| TogetherMember {
                name: name.to_owned(),
                ..TogetherMember::default()
            };
            let worktree = WorktreeInfo {
                repository: "app".to_owned(),
                name: "merging..together".to_owned(),
                path: "/home/me/there".to_owned(),
                together: Some(Together {
                    step,
                    base: "main".to_owned(),
                    members: vec![member("a"), member("b")],
                    ..Together::default()
                }),
                ..WorktreeInfo::default()
            };
            worktree_table(&[worktree], &[], "/home/me")
        };
        let table = told(TogetherStep::Testing);
        assert!(
            table.contains("merging a, b into main: running the tests"),
            "{table}"
        );
        let table = told(TogetherStep::Failed("exit code 1".to_owned()));
        assert!(
            table.contains("into main: the tests failed, exit code 1"),
            "{table}"
        );
        // An agent that repaired is not told of a branch.
        let ready = ready_in_words(&Comparison::default());
        assert!(
            ready.starts_with("Gypaete runs the tests again now."),
            "{ready}"
        );
    }

    #[test]
    fn what_is_left_in_a_worktree_is_said_unless_somebody_may_work_there() {
        let left = |commits, files| Remains {
            commits,
            files,
            ..Remains::default()
        };
        let said = |remains: &Remains| remains_in_words(remains, &[]);
        assert_eq!(said(&left(0, 0)).as_deref(), Some("merged"));
        assert_eq!(
            said(&left(2, 1)).as_deref(),
            Some("left unfinished: 2 commits, 1 file not committed")
        );
        assert_eq!(
            said(&left(1, 0)).as_deref(),
            Some("left unfinished: 1 commit")
        );
        let program = |session: Option<&str>| ProgramThere {
            name: "cargo".to_owned(),
            session: session.map(SessionId::new),
        };
        let busy = |remains, session| Remains {
            programs: vec![program(session)],
            ..remains
        };
        assert_eq!(
            said(&busy(left(0, 0), None)).as_deref(),
            Some("merged, still in use by cargo")
        );
        assert_eq!(said(&busy(left(2, 1), None)), None);
        // What runs in a session of the worktree is not somebody else.
        assert_eq!(
            remains_in_words(&busy(left(0, 0), Some("4")), &["4"]).as_deref(),
            Some("merged")
        );
        assert_eq!(remains_in_words(&left(2, 1), &["4"]), None);
    }
}
