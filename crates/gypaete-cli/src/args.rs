//! The command line of `gypaete`.

use std::ffi::OsString;
use std::path::PathBuf;

use gypaete_client::{AgentChoice, REPLACE_OPTION, SessionId};

use crate::topic::{self, TopicCommand};

pub(crate) const USAGE: &str = "\
Usage: gypaete <command>

Sessions:
  list                      List the sessions
  new [options] [-- <program> [<argument>...]]
                            Start a program in a new session, and attach to
                            it; without a program, start your shell
      -n, --name <name>         Name the session
      -C, --cwd <directory>     Start the program there, not in the current
                                directory
      -d, --detached            Do not attach: print the session and return
      -c, --conversation        Run an agent without its terminal: the window
                                shows its conversation itself. With
                                --detached, and for Claude Code only
      -a, --agent <agent>       Start the program as this agent (claude,
                                codex), so that it reports its status, or as
                                a plain program (none); by default, the name
                                of the program tells
      -w, --worktree <branch>   Start the program in the worktree of this
                                branch. A branch without one gets one, the
                                branch is created if need be, and the setup
                                script of the repository runs first
      -r, --repository <name>   With --worktree: the repository, instead of
                                the one the directory is in
      -b, --base <commit>       With --worktree: where a branch that is
                                created starts, instead of what the
                                repository has checked out
  attach <session>          Show a session in this terminal; Ctrl+\\ detaches.
                            A session that is stopped is started again first
  close <session>...        End sessions: their programs are hung up on, and
                            nothing is kept of them

Repositories and worktrees:
  repo add [-n <name>] [<directory>]
                            Make the git repository of a directory known,
                            the current one by default: worktrees of it can
                            then be created, and its sessions are told apart.
                            Without a name it is called after its directory,
                            and the name is printed
  repo list                 List the repositories
  repo remove <name>...     Forget repositories; nothing is deleted
  repo review <name> on|off Have the work of its worktrees reviewed by an
                            agent that did not write it when it is ready,
                            as by default, or not
  repo pull-requests <name> on|off
                            Have the work of its worktrees merged by pull
                            request on GitHub, through the gh program, or on
                            this machine, as by default
  repo join <name> <computer>
                            Join the main branch it has on a paired computer
                            into the one here, once both have commits the
                            other lacks: tested first, if it has tests
  project [<repository>]    Show a repository at a glance: its last commits,
                            its branches and who works there. Without a
                            name, the one the current directory is in
  worktree list [<repository>]
                            List the worktrees of one repository, or of all
  worktree remove [options] <worktree>...
                            Delete worktrees; their branches stay
      -r, --repository <name>   The repository, instead of the one the
                                current directory is in
      -f, --force               Also when they hold work that is not
                                committed, which is then lost
  ready [options] [<summary>]
                            Say that the work of the worktree the current
                            directory is in is ready to be merged: for its
                            agent to type, once it has taken in the branch of
                            the main working tree, run the tests and
                            committed. The summary says what was done.
                            Refused when it could not be merged as it is
      -C, --cwd <directory>     The worktree this directory is in instead
      --undo                    It is not ready any more
      --answer <number> <why>   Why a blocking point of its reviewer was not
                                corrected; once for each such point
                            A card for the user can be given on the
                            standard input: ready --help says how
  reviewed                  Say what the work of the worktree was found to
                            be: for the reviewer that Gypaete starts when it
                            is ready to type. What it found is on the
                            standard input; reviewed --help says how it is
                            written
  foreseen                  Say which files topics would change: for the agent
                            that auto-mode asks before a batch to type;
                            foreseen --help says how it is written
  propose                   List the other agents and worktrees of the
                            repository, and how to pass a request on to them
  propose [options] <summary>
                            Pass on what has nothing to do with the work of
                            the session this is typed in: for its agent to
                            type. The summary says what it is about, and the
                            standard input is the message for the other
                            agent. With --in and --name, nothing starts until
                            the user says so in the window
      -t, --to <session>        Hand it over to the agent of this session,
                                which is given it once it is at rest
          --now                 With --to: after the step it is at, when it is
                                at work. For what changes its direction, or
                                to ask it to stop
      -i, --in <worktree>       Propose to start an agent in this worktree,
                                which has none
      -n, --name <name>         Propose to start one in a new worktree, which
                                is called this, with its branch
      -T, --topic <topic>       The topic it is for, one of those that
                                topic list shows: always say it when there is
                                one. With nobody on it, --name can be left
                                out. It is refused when an agent, a worktree
                                or a proposal is on that topic already, here
                                or on a paired computer: you are told which,
                                and what you can do
          --beside              Propose it all the same, for a second agent
                                that is really wanted on that topic
      -a, --agent <agent>       What it runs with. With --in and --name all
      -m, --model <model>       three are needed: the user reads them before
      -e, --effort <effort>     they start it, and can change them
  ask [--read <file>] [--replaces <number>] <title>
                            Ask the user of the session this is typed in to
                            decide something: for its agent to type. What
                            they have to know, the questions and their
                            choices are on the standard input; ask --help
                            says how they are written. Returns at once: the
                            answer comes to the agent as a message
  ask --answered <number> <answer>
                            Say what the user answered in the terminal
  ask --withdraw <number> <why>
                            Take back a question of this session that the
                            user has not answered
  follow <point>            Write down something the user wants to come back
                            to, among what waits for them in the window
  tell <title>              Show the user of the session this is typed in
                            an explanation, beside its terminal: for its
                            agent to type. The Markdown is on the standard
                            input; tell --help says when
  topic <command>           Read and change the topics of the project, which
                            are files of its repository: what it works on,
                            and where that stands. topic --help says how

  daemon                    Run the daemon in the foreground; the other
                            commands start one when none is running
      --replace                 In the place of the daemon that runs, which
                                is asked to stop first
  daemon stop               Stop the daemon. Its sessions keep running, and
                            the next command starts a daemon that finds
                            them
  daemon restart            Replace the daemon by one of this program, as
                            after an upgrade. Its sessions keep running

Voice:
  voice models              List the models that write what you say
  voice try                 Speak, and compare what they write

Other computers:
  pair [--name <name>]      Ask for this computer to be paired with
                            another, for two minutes: it shows a line to
                            type there, then a code to compare on both.
                            Each can then type in the terminals of the other
  pair with <line> [--name <name>]
                            Pair with the computer that shows this line
  pair --phone              Show a code that the application of Gypaete on
                            a phone reads to be paired with this computer
  computer list             List the paired computers and phones
  computer forget <name>... Forget computers: they are refused at once
  computer accept on|off    Let the paired computers in, or not
  computer offline on|off   No connection either way, or again
  computer anywhere on|off  Reach them from other networks too, through a
                            relay when there is no direct way, or not
  computer relays [set <address>...]
                            The relays, in order, or set them
  computer disconnect <name>...
                            Refuse computers until they are connected again
  computer connect <name>...
                            Let disconnected computers in again

Options:
  --computer <name>         Run the command on a paired computer: list, new,
                            attach, close, repo, project, worktree and daemon
                            stop or restart. Paths are those of that computer
  -h, --help                Print this help
  -V, --version             Print the version

Environment:
  GYPAETE_RUNTIME_DIR       Where the sockets are, instead of a directory
                            under $XDG_RUNTIME_DIR
  GYPAETE_DATA_DIR          Where the daemon keeps the list of repositories
                            and creates worktrees, instead of a directory
                            under $XDG_DATA_HOME
  GYPAETE_LOG               What is logged: off, error, warn (the default),
                            info, debug or trace

The setup script of a repository is the program .gypaete/setup in its main
working tree. It runs in each new worktree, in the terminal of the session
that asked for it, with GYPAETE_REPOSITORY set to the main working tree.
The program .gypaete/teardown there runs once a worktree was removed, with
GYPAETE_WORKTREE set to where it was, to clear what is kept for it elsewhere.
";

/// Where a request that is off topic goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    /// To the agent of this session.
    Session(String),
    /// To an agent to start in this worktree, which has none.
    Worktree(String),
    /// To one to start in a new worktree of this name.
    New(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Version,
    List,
    New(New),
    Attach(SessionId),
    Close(Vec<SessionId>),
    RepoAdd {
        /// `None` for the current directory.
        directory: Option<PathBuf>,
        /// Empty for the name of the repository's directory.
        name: String,
    },
    RepoList,
    RepoRemove(Vec<String>),
    RepoReview {
        repository: String,
        on: bool,
    },
    RepoPullRequests {
        repository: String,
        on: bool,
    },
    RepoJoin {
        repository: String,
        /// The paired computer whose main branch is joined.
        computer: String,
    },
    Project {
        /// Empty for the repository the current directory is in.
        repository: String,
    },
    WorktreeList {
        /// Empty for every repository.
        repository: String,
    },
    WorktreeRemove {
        /// Empty for the repository the current directory is in.
        repository: String,
        force: bool,
        worktrees: Vec<String>,
    },
    Ready {
        /// `None` for the current directory.
        directory: Option<PathBuf>,
        /// Take it back.
        undo: bool,
        /// Empty for none.
        summary: String,
        /// The number of each blocking point of its reviewer that was not
        /// corrected, and why.
        answers: Vec<(u32, String)>,
    },
    ReadyHelp,
    /// Say what a review found, from the standard input.
    Reviewed,
    ReviewedHelp,
    /// Say which files topics would change, from the standard input.
    Foreseen,
    ForeseenHelp,
    /// Say where a request that is off topic can go.
    Elsewhere,
    Propose {
        destination: Destination,
        /// The topic it is for; empty for none, or for that of its worktree.
        topic: String,
        /// To be proposed also where somebody is on that topic.
        beside: bool,
        /// For an agent that is at work to be given it before it is at rest.
        now: bool,
        /// Empty for a session that is there: its agent runs already.
        choice: AgentChoice,
        summary: String,
    },
    AskHelp,
    /// Ask the user something, which the standard input says.
    Ask {
        title: String,
        /// What to read before answering.
        document: Option<PathBuf>,
        /// The question of the same session it takes the place of.
        replaces: Option<u64>,
    },
    /// Say what the user answered to a question in the terminal.
    Answered {
        id: u64,
        answer: String,
    },
    /// Take back a question that is not answered.
    Withdraw {
        id: u64,
        reason: String,
    },
    /// Write down something to come back to.
    Follow(String),
    TellHelp,
    /// Show the user an explanation, which the standard input has, under
    /// this title.
    Tell(String),
    /// Read or change the topics of the project.
    Topic(TopicCommand),
    Daemon {
        /// In the place of the daemon that runs, instead of leaving it
        /// alone.
        replace: bool,
    },
    DaemonStop,
    DaemonRestart,
    /// Runs the host of one session. Started by the daemon, not by hand:
    /// the arguments are those of `HostConfig::from_args`.
    Host(Vec<OsString>),
    /// Reports what an agent says to one of its hooks. Run by the agent,
    /// not by hand: the argument is the name of the agent, and what it says
    /// comes on the standard input.
    Hook(Vec<OsString>),
    /// Shows the status line of an agent, and reports what it says there of
    /// the limits of its account. Run by the agent, not by hand: the
    /// arguments are the name of the agent, then `--then` and the command of
    /// the status line the user had, if they had one.
    StatusLine(Vec<OsString>),
    /// Runs a setup script, then becomes a program. Started by the daemon
    /// in a session whose worktree was just created, not by hand: the
    /// arguments are the script, `--`, then the program and its arguments,
    /// or nothing for the shell of the user.
    AfterSetup(Vec<OsString>),
    /// Waits for the user to say so, then becomes a program. Started by
    /// the daemon in a session that was stopped and is started again, not
    /// by hand: the arguments are `--`, then the program and its
    /// arguments.
    RunAgain(Vec<OsString>),
    /// Loads the environment of the project, then becomes a program. Started
    /// by the daemon in a session of a project that describes one, not by
    /// hand: the arguments are `--`, then the program and its arguments, or
    /// nothing for the shell of the user.
    WithEnvironment(Vec<OsString>),
    /// Loads the environment of the project again for an agent that runs.
    /// Run by the hooks of the agent, not by hand: the arguments are the
    /// name of the agent, where it was started, and the script to write.
    KeepEnvironment(Vec<OsString>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct New {
    pub(crate) name: String,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) detached: bool,
    /// The agent runs without its terminal.
    pub(crate) conversation: bool,
    /// The agent the program is; empty to tell from its name.
    pub(crate) agent: String,
    /// The branch in whose worktree the program starts.
    pub(crate) worktree: Option<String>,
    /// With `worktree`: its repository; empty for the one of the directory.
    pub(crate) repository: String,
    /// With `worktree`: where a branch that is created starts; empty for
    /// what the repository has checked out.
    pub(crate) base: String,
    pub(crate) program: Vec<String>,
}

/// Parses the arguments that follow the name of the program. The error is a
/// sentence for the user.
pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Err("a command is expected".to_owned());
    };
    // The arguments of a host are paths and a command line: they are passed
    // on as they are, valid Unicode or not. So are those of a program that
    // waits for its worktree to be set up, for its environment or for the
    // user.
    if command == "host" {
        return Ok(Command::Host(args.collect()));
    }
    if command == "after-setup" {
        return Ok(Command::AfterSetup(args.collect()));
    }
    if command == "run-again" {
        return Ok(Command::RunAgain(args.collect()));
    }
    if command == "with-environment" {
        return Ok(Command::WithEnvironment(args.collect()));
    }
    // A hook is never refused for its arguments: the agent that runs it
    // would take the refusal for an answer.
    if command == "hook" {
        return Ok(Command::Hook(args.collect()));
    }
    if command == "status-line" {
        return Ok(Command::StatusLine(args.collect()));
    }
    if command == "keep-environment" {
        return Ok(Command::KeepEnvironment(args.collect()));
    }

    let mut rest = Vec::new();
    for arg in args {
        match arg.into_string() {
            Ok(arg) => rest.push(arg),
            Err(arg) => return Err(format!("{} is not valid Unicode", arg.display())),
        }
    }
    let command = command.to_string_lossy().into_owned();
    match command.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" => Ok(Command::Version),
        "list" | "ls" => no_arguments(&command, &rest).map(|()| Command::List),
        "daemon" => match rest.as_slice() {
            [] => Ok(Command::Daemon { replace: false }),
            [option] if option == REPLACE_OPTION => Ok(Command::Daemon { replace: true }),
            [what] if what == "stop" => Ok(Command::DaemonStop),
            [what] if what == "restart" => Ok(Command::DaemonRestart),
            _ => Err("daemon expects stop, restart, --replace or nothing".to_owned()),
        },
        "new" => parse_new(rest).map(Command::New),
        "attach" => match rest.as_slice() {
            [session] if !session.starts_with('-') => {
                Ok(Command::Attach(SessionId::new(session.as_str())))
            }
            _ => Err("attach expects one session".to_owned()),
        },
        "close" => {
            if rest.is_empty() || rest.iter().any(|session| session.starts_with('-')) {
                return Err("close expects one session or more".to_owned());
            }
            Ok(Command::Close(
                rest.into_iter().map(SessionId::new).collect(),
            ))
        }
        "repo" => parse_repo(rest),
        "project" => match rest.as_slice() {
            [] => Ok(Command::Project {
                repository: String::new(),
            }),
            [repository] if !repository.starts_with('-') => Ok(Command::Project {
                repository: repository.clone(),
            }),
            _ => Err("project expects one repository at most".to_owned()),
        },
        "worktree" => parse_worktree(rest),
        "ready" => parse_ready(rest),
        "foreseen" => match rest.as_slice() {
            [] => Ok(Command::Foreseen),
            [help] if matches!(help.as_str(), "-h" | "--help") => Ok(Command::ForeseenHelp),
            _ => Err(
                "foreseen takes what is foreseen on the standard input, and no argument".to_owned(),
            ),
        },
        "reviewed" => match rest.as_slice() {
            [] => Ok(Command::Reviewed),
            [help] if matches!(help.as_str(), "-h" | "--help") => Ok(Command::ReviewedHelp),
            _ => Err(
                "reviewed takes what was found on the standard input, and no argument".to_owned(),
            ),
        },
        "propose" => parse_propose(rest),
        "ask" => parse_ask(rest),
        "follow" => parse_follow(rest),
        "tell" => parse_tell(rest),
        "topic" => topic::parse(rest).map(Command::Topic),
        _ => Err(format!("{command:?} is not a command")),
    }
}

fn no_arguments(command: &str, rest: &[String]) -> Result<(), String> {
    match rest.first() {
        Some(unexpected) => Err(format!("{command} takes no argument, got {unexpected:?}")),
        None => Ok(()),
    }
}

/// The arguments of a command, one at a time.
pub(crate) struct Arguments {
    command: &'static str,
    pub(crate) rest: std::vec::IntoIter<String>,
}

/// One argument of a command.
pub(crate) enum Argument {
    /// An option, as it was written, and the value written with it as
    /// `--option=value`, if any.
    Option(String, Option<String>),
    /// `--`: what follows is not for the command to interpret.
    End,
    Word(String),
}

impl Arguments {
    pub(crate) fn new(command: &'static str, args: Vec<String>) -> Self {
        Self {
            command,
            rest: args.into_iter(),
        }
    }

    pub(crate) fn next(&mut self) -> Option<Argument> {
        let arg = self.rest.next()?;
        Some(if arg == "--" {
            Argument::End
        } else if let Some((option, value)) = arg.split_once('=')
            && option.starts_with("--")
        {
            Argument::Option(option.to_owned(), Some(value.to_owned()))
        } else if arg.starts_with('-') && arg.len() > 1 {
            Argument::Option(arg, None)
        } else {
            Argument::Word(arg)
        })
    }

    /// The value of an option: the one written with it, or the next
    /// argument.
    pub(crate) fn value(&mut self, option: &str, inline: Option<String>) -> Result<String, String> {
        inline
            .or_else(|| self.rest.next())
            .ok_or_else(|| format!("{option} expects a value"))
    }

    pub(crate) fn unknown(&self, option: &str) -> String {
        format!("{} has no option {option}", self.command)
    }
}

/// Checks that an option that takes no value was given none.
pub(crate) fn flag(option: &str, inline: Option<String>) -> Result<(), String> {
    match inline {
        Some(_) => Err(format!("{option} takes no value")),
        None => Ok(()),
    }
}

fn parse_new(args: Vec<String>) -> Result<New, String> {
    let mut new = New::default();
    let mut args = Arguments::new("new", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::End => {
                new.program = args.rest.by_ref().collect();
                if new.program.is_empty() {
                    return Err("a program is expected after --".to_owned());
                }
            }
            Argument::Option(option, inline) => match option.as_str() {
                "-n" | "--name" => new.name = args.value(&option, inline)?,
                "-C" | "--cwd" => new.cwd = Some(PathBuf::from(args.value(&option, inline)?)),
                "-d" | "--detached" => {
                    flag(&option, inline)?;
                    new.detached = true;
                }
                "-c" | "--conversation" => {
                    flag(&option, inline)?;
                    new.conversation = true;
                }
                "-a" | "--agent" => new.agent = args.value(&option, inline)?,
                "-w" | "--worktree" => new.worktree = Some(args.value(&option, inline)?),
                "-r" | "--repository" => new.repository = args.value(&option, inline)?,
                "-b" | "--base" => new.base = args.value(&option, inline)?,
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => {
                return Err(format!(
                    "unexpected argument {word:?}; a program is given after --"
                ));
            }
        }
    }
    if new.conversation && !new.detached {
        return Err("--conversation only goes with --detached: the window shows it".to_owned());
    }
    if new.worktree.is_none() {
        for (option, value) in [("--repository", &new.repository), ("--base", &new.base)] {
            if !value.is_empty() {
                return Err(format!("{option} only goes with --worktree"));
            }
        }
    }
    Ok(new)
}

/// A repository, and whether something is on there.
fn on_or_off(command: &str, rest: &[String]) -> Result<(String, bool), String> {
    match rest {
        [repository, on] if !repository.starts_with('-') && matches!(on.as_str(), "on" | "off") => {
            Ok((repository.clone(), on == "on"))
        }
        _ => Err(format!("{command} expects a repository, then on or off")),
    }
}

fn parse_repo(args: Vec<String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let action = args.next();
    let rest: Vec<String> = args.collect();
    match action.as_deref() {
        Some("add") => {
            let mut directory = None;
            let mut name = String::new();
            let mut args = Arguments::new("repo add", rest);
            while let Some(argument) = args.next() {
                match argument {
                    Argument::Option(option, inline) => match option.as_str() {
                        "-n" | "--name" => name = args.value(&option, inline)?,
                        _ => return Err(args.unknown(&option)),
                    },
                    Argument::Word(word) if directory.is_none() => {
                        directory = Some(PathBuf::from(word));
                    }
                    Argument::Word(_) | Argument::End => {
                        return Err("repo add expects one directory at most".to_owned());
                    }
                }
            }
            Ok(Command::RepoAdd { directory, name })
        }
        Some("list" | "ls") => no_arguments("repo list", &rest).map(|()| Command::RepoList),
        Some("remove" | "rm") => {
            if rest.is_empty() || rest.iter().any(|name| name.starts_with('-')) {
                return Err("repo remove expects one repository or more".to_owned());
            }
            Ok(Command::RepoRemove(rest))
        }
        Some("review") => on_or_off("repo review", &rest)
            .map(|(repository, on)| Command::RepoReview { repository, on }),
        Some("pull-requests") => on_or_off("repo pull-requests", &rest)
            .map(|(repository, on)| Command::RepoPullRequests { repository, on }),
        Some("join") => match rest.as_slice() {
            [repository, computer]
                if !repository.starts_with('-') && !computer.starts_with('-') =>
            {
                Ok(Command::RepoJoin {
                    repository: repository.clone(),
                    computer: computer.clone(),
                })
            }
            _ => Err("repo join expects a repository, then a paired computer".to_owned()),
        },
        Some(other) => Err(format!(
            "repo has no command {other:?}: it has add, list, remove, review, pull-requests and \
             join"
        )),
        None => Err(
            "repo expects a command: add, list, remove, review, pull-requests or join".to_owned(),
        ),
    }
}

fn parse_worktree(args: Vec<String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let action = args.next();
    let rest: Vec<String> = args.collect();
    match action.as_deref() {
        Some("list" | "ls") => match rest.as_slice() {
            [] => Ok(Command::WorktreeList {
                repository: String::new(),
            }),
            [repository] if !repository.starts_with('-') => Ok(Command::WorktreeList {
                repository: repository.clone(),
            }),
            _ => Err("worktree list expects one repository at most".to_owned()),
        },
        Some("remove" | "rm") => {
            let mut repository = String::new();
            let mut force = false;
            let mut worktrees = Vec::new();
            let mut args = Arguments::new("worktree remove", rest);
            while let Some(argument) = args.next() {
                match argument {
                    Argument::Option(option, inline) => match option.as_str() {
                        "-r" | "--repository" => repository = args.value(&option, inline)?,
                        "-f" | "--force" => {
                            flag(&option, inline)?;
                            force = true;
                        }
                        _ => return Err(args.unknown(&option)),
                    },
                    Argument::Word(word) => worktrees.push(word),
                    // What follows is a worktree, whatever it looks like.
                    Argument::End => worktrees.extend(args.rest.by_ref()),
                }
            }
            if worktrees.is_empty() {
                return Err("worktree remove expects one worktree or more".to_owned());
            }
            Ok(Command::WorktreeRemove {
                repository,
                force,
                worktrees,
            })
        }
        Some(other) => Err(format!(
            "worktree has no command {other:?}: it has list and remove"
        )),
        None => Err("worktree expects a command: list or remove".to_owned()),
    }
}

fn parse_propose(args: Vec<String>) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Elsewhere);
    }
    let mut destinations = Vec::new();
    let (mut topic, mut beside, mut now) = (String::new(), false, false);
    let mut choice = AgentChoice::default();
    let mut words = Vec::new();
    let mut args = Arguments::new("propose", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "-t" | "--to" => {
                    destinations.push(Destination::Session(args.value(&option, inline)?));
                }
                "-i" | "--in" => {
                    destinations.push(Destination::Worktree(args.value(&option, inline)?));
                }
                "-n" | "--name" => {
                    destinations.push(Destination::New(args.value(&option, inline)?));
                }
                "-T" | "--topic" => topic = args.value(&option, inline)?,
                "--beside" => beside = true,
                "--now" => now = true,
                "-a" | "--agent" => choice.agent = args.value(&option, inline)?,
                "-m" | "--model" => choice.model = args.value(&option, inline)?,
                "-e" | "--effort" => choice.effort = args.value(&option, inline)?,
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let destination = match destinations.pop() {
        Some(destination) if destinations.is_empty() => destination,
        // Its worktree is called as it is.
        None if !topic.is_empty() => Destination::New(topic.clone()),
        _ => {
            return Err(
                "propose expects one of --to, --in, --name and --topic: alone, it lists where a request \
                 can go"
                    .to_owned(),
            );
        }
    };
    if matches!(destination, Destination::Session(_)) {
        if choice != AgentChoice::default() {
            return Err(
                "propose takes no --agent, --model or --effort with --to: that agent runs already"
                    .to_owned(),
            );
        }
        if beside || !topic.is_empty() {
            return Err(
                "propose takes no --topic and no --beside with --to: that agent is on its topic"
                    .to_owned(),
            );
        }
    } else if now {
        return Err("propose takes --now with --to only: the others wait for the user".to_owned());
    } else if [&choice.agent, &choice.model, &choice.effort]
        .iter()
        .any(|part| part.is_empty())
    {
        return Err(
            "propose expects --agent, --model and --effort with --in, --name and --topic, for the user to \
             know what they start: alone, it lists what there is to choose from"
                .to_owned(),
        );
    }
    if words.is_empty() {
        return Err("propose expects what it is about, in one line".to_owned());
    }
    Ok(Command::Propose {
        destination,
        topic,
        beside,
        now,
        choice,
        summary: words.join(" "),
    })
}

fn parse_ask(args: Vec<String>) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::AskHelp);
    }
    let mut document = None;
    let mut replaces = None;
    // What is said of a question that is there: answered, or taken back.
    let mut about: Option<(&str, u64)> = None;
    let mut words = Vec::new();
    let mut args = Arguments::new("ask", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "-h" | "--help" => return Ok(Command::AskHelp),
                "--read" => document = Some(PathBuf::from(args.value(&option, inline)?)),
                "--answered" | "--withdraw" | "--replaces" => {
                    let number = args.value(&option, inline)?;
                    let id = number
                        .parse()
                        .map_err(|_| format!("{number:?} is not the number of a question"))?;
                    match option.as_str() {
                        "--replaces" => replaces = Some(id),
                        "--answered" => about = Some(("--answered", id)),
                        _ => about = Some(("--withdraw", id)),
                    }
                }
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let words = words.join(" ");
    match about {
        Some((option, _)) if document.is_some() || replaces.is_some() => Err(format!(
            "ask {option} takes neither a file nor a question to replace: it is about one that \
             is there"
        )),
        Some(("--answered", _)) if words.is_empty() => {
            Err("ask --answered expects what the user decided".to_owned())
        }
        Some(("--answered", id)) => Ok(Command::Answered { id, answer: words }),
        Some(_) if words.is_empty() => {
            Err("ask --withdraw expects why, in one line: the user reads it".to_owned())
        }
        Some((_, id)) => Ok(Command::Withdraw { id, reason: words }),
        None if words.is_empty() => {
            Err("ask expects what it is about, in one line; ask --help says the rest".to_owned())
        }
        None => Ok(Command::Ask {
            title: words,
            document,
            replaces,
        }),
    }
}

fn parse_follow(args: Vec<String>) -> Result<Command, String> {
    let mut words = Vec::new();
    let mut args = Arguments::new("follow", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, _) => return Err(args.unknown(&option)),
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    if words.is_empty() {
        return Err("follow expects what to come back to".to_owned());
    }
    Ok(Command::Follow(words.join(" ")))
}

fn parse_tell(args: Vec<String>) -> Result<Command, String> {
    let mut words = Vec::new();
    let mut args = Arguments::new("tell", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, _) if matches!(option.as_str(), "-h" | "--help") => {
                return Ok(Command::TellHelp);
            }
            Argument::Option(option, _) => return Err(args.unknown(&option)),
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    if words.is_empty() {
        return Ok(Command::TellHelp);
    }
    Ok(Command::Tell(words.join(" ")))
}

fn parse_ready(args: Vec<String>) -> Result<Command, String> {
    let mut directory = None;
    let mut undo = false;
    let mut words = Vec::new();
    let mut answers = Vec::new();
    let mut args = Arguments::new("ready", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "-C" | "--cwd" => directory = Some(PathBuf::from(args.value(&option, inline)?)),
                "--undo" => {
                    flag(&option, inline)?;
                    undo = true;
                }
                "-h" | "--help" => return Ok(Command::ReadyHelp),
                "--answer" => {
                    let number = args.value(&option, inline)?;
                    let number = number.trim().trim_start_matches('#');
                    let number = number.parse::<u32>().ok().filter(|number| *number > 0);
                    let Some(number) = number else {
                        return Err(
                            "--answer expects the number of a point, then why it was not \
                                    corrected"
                                .to_owned(),
                        );
                    };
                    let why = args.value(&option, None)?;
                    if why.trim().is_empty() {
                        return Err(format!(
                            "--answer {number} expects why it was not corrected"
                        ));
                    }
                    answers.push((number, why));
                }
                _ => return Err(args.unknown(&option)),
            },
            // A summary that was not quoted is one all the same.
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    if undo && !(words.is_empty() && answers.is_empty()) {
        return Err("ready takes no summary and no answer with --undo".to_owned());
    }
    Ok(Command::Ready {
        directory,
        undo,
        summary: words.join(" "),
        answers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Command, String> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn a_question_is_asked_or_said_to_be_answered() {
        let ask = |words: &[&str]| parse_words(&[&["ask"], words].concat());
        assert_eq!(ask(&[]), Ok(Command::AskHelp));
        assert_eq!(ask(&["Merge", "--help"]), Ok(Command::AskHelp));
        assert_eq!(
            ask(&["--read", "docs/adr/0043.md", "Accept", "it"]),
            Ok(Command::Ask {
                title: "Accept it".to_owned(),
                document: Some(PathBuf::from("docs/adr/0043.md")),
                replaces: None,
            })
        );
        assert_eq!(
            ask(&["--replaces", "16", "--read", "a.md", "Accept", "it"]),
            Ok(Command::Ask {
                title: "Accept it".to_owned(),
                document: Some(PathBuf::from("a.md")),
                replaces: Some(16),
            })
        );
        assert_eq!(
            ask(&["--withdraw", "16", "Asked", "again"]),
            Ok(Command::Withdraw {
                id: 16,
                reason: "Asked again".to_owned(),
            })
        );
        assert!(ask(&["--withdraw", "16"]).is_err());
        assert!(ask(&["--withdraw", "16", "--replaces", "15", "Why"]).is_err());
        assert!(ask(&["--replaces", "x", "Title"]).is_err());
        assert_eq!(
            ask(&["--answered", "12", "Yes, both"]),
            Ok(Command::Answered {
                id: 12,
                answer: "Yes, both".to_owned(),
            })
        );
        assert!(ask(&["--answered", "12"]).is_err());
        assert!(ask(&["--answered", "one", "Yes"]).is_err());
        assert!(ask(&["--answered=12", "--read", "a", "Yes"]).is_err());
        assert!(ask(&["--read", "a"]).is_err());
        assert!(ask(&["--now", "Yes"]).is_err());

        let follow = |words: &[&str]| parse_words(&[&["follow"], words].concat());
        let point = Ok(Command::Follow("Try the icon".to_owned()));
        assert_eq!(follow(&["Try the", "icon"]), point);
        assert!(follow(&[]).is_err());
        assert!(follow(&["--done", "1"]).is_err());

        let tell = |words: &[&str]| parse_words(&[&["tell"], words].concat());
        assert_eq!(tell(&[]), Ok(Command::TellHelp));
        assert_eq!(tell(&["Why", "--help"]), Ok(Command::TellHelp));
        let told = Ok(Command::Tell("Why it compiles".to_owned()));
        assert_eq!(tell(&["Why it", "compiles"]), told);
        assert!(tell(&["--read", "a", "Why"]).is_err());
    }

    #[test]
    fn commands_are_recognised() {
        assert_eq!(parse_words(&["list"]), Ok(Command::List));
        assert_eq!(parse_words(&["ls"]), Ok(Command::List));
        assert_eq!(
            parse_words(&["daemon"]),
            Ok(Command::Daemon { replace: false })
        );
        assert_eq!(
            parse_words(&["daemon", "--replace"]),
            Ok(Command::Daemon { replace: true })
        );
        assert_eq!(parse_words(&["daemon", "stop"]), Ok(Command::DaemonStop));
        assert_eq!(
            parse_words(&["daemon", "restart"]),
            Ok(Command::DaemonRestart)
        );
        assert_eq!(
            parse_words(&["daemon", "pause"]),
            Err("daemon expects stop, restart, --replace or nothing".to_owned())
        );
        assert_eq!(
            parse_words(&["daemon", "stop", "now"]),
            Err("daemon expects stop, restart, --replace or nothing".to_owned())
        );
        assert_eq!(parse_words(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_words(&["-V"]), Ok(Command::Version));
        assert_eq!(
            parse_words(&["attach", "3"]),
            Ok(Command::Attach(SessionId::new("3")))
        );
        assert_eq!(
            parse_words(&["close", "1", "2"]),
            Ok(Command::Close(vec![
                SessionId::new("1"),
                SessionId::new("2")
            ]))
        );
        // A hook takes whatever it is given: it must not fail on it.
        assert_eq!(
            parse_words(&["hook", "claude", "--help"]),
            Ok(Command::Hook(
                ["claude", "--help"].map(OsString::from).to_vec()
            ))
        );
        assert_eq!(parse_words(&["hook"]), Ok(Command::Hook(Vec::new())));
        // A host receives its arguments untouched, and so does what sets a
        // worktree up.
        assert_eq!(
            parse_words(&["host", "--socket", "/run/x.sock", "--", "sh", "--help"]),
            Ok(Command::Host(
                ["--socket", "/run/x.sock", "--", "sh", "--help"]
                    .map(OsString::from)
                    .to_vec()
            ))
        );
        assert_eq!(
            parse_words(&["run-again", "--", "make", "-h"]),
            Ok(Command::RunAgain(
                ["--", "make", "-h"]
                    .into_iter()
                    .map(OsString::from)
                    .collect()
            ))
        );
        assert_eq!(
            parse_words(&["with-environment", "--", "claude", "-h"]),
            Ok(Command::WithEnvironment(
                ["--", "claude", "-h"].map(OsString::from).to_vec()
            ))
        );
        assert_eq!(
            parse_words(&["after-setup", "/repo/.gypaete/setup", "--", "claude", "-h"]),
            Ok(Command::AfterSetup(
                ["/repo/.gypaete/setup", "--", "claude", "-h"]
                    .map(OsString::from)
                    .to_vec()
            ))
        );
    }

    #[test]
    fn new_takes_options_then_a_program() {
        assert_eq!(parse_words(&["new"]), Ok(Command::New(New::default())));
        assert_eq!(
            parse_words(&[
                "new", "-d", "--name", "api", "-C", "/srv", "--", "claude", "--name", "-d"
            ]),
            Ok(Command::New(New {
                name: "api".to_owned(),
                cwd: Some(PathBuf::from("/srv")),
                detached: true,
                program: vec!["claude".to_owned(), "--name".to_owned(), "-d".to_owned()],
                ..New::default()
            }))
        );
        assert_eq!(
            parse_words(&["new", "--name=a=b", "--cwd=/tmp"]),
            Ok(Command::New(New {
                name: "a=b".to_owned(),
                cwd: Some(PathBuf::from("/tmp")),
                ..New::default()
            }))
        );
        for words in [
            &["new", "-a", "claude", "--", "my-claude"][..],
            &["new", "--agent=claude", "--", "my-claude"],
        ] {
            assert_eq!(
                parse_words(words),
                Ok(Command::New(New {
                    agent: "claude".to_owned(),
                    program: vec!["my-claude".to_owned()],
                    ..New::default()
                }))
            );
        }
    }

    #[test]
    fn new_can_start_an_agent_without_its_terminal() {
        assert_eq!(
            parse_words(&["new", "-d", "-c", "--", "claude", "hello"]),
            Ok(Command::New(New {
                detached: true,
                conversation: true,
                program: vec!["claude".to_owned(), "hello".to_owned()],
                ..New::default()
            }))
        );
    }

    #[test]
    fn new_can_start_in_the_worktree_of_a_branch() {
        assert_eq!(
            parse_words(&["new", "-w", "feat/scroll", "--", "claude"]),
            Ok(Command::New(New {
                worktree: Some("feat/scroll".to_owned()),
                program: vec!["claude".to_owned()],
                ..New::default()
            }))
        );
        assert_eq!(
            parse_words(&[
                "new",
                "--worktree=fix",
                "--repository",
                "gypaete",
                "-b",
                "origin/main",
                "-d"
            ]),
            Ok(Command::New(New {
                worktree: Some("fix".to_owned()),
                repository: "gypaete".to_owned(),
                base: "origin/main".to_owned(),
                detached: true,
                ..New::default()
            }))
        );
    }

    #[test]
    fn repositories_and_worktrees_have_their_commands() {
        assert_eq!(
            parse_words(&["repo", "add"]),
            Ok(Command::RepoAdd {
                directory: None,
                name: String::new()
            })
        );
        for words in [
            &["repo", "add", "--name", "site", "/srv/checkout"][..],
            &["repo", "add", "/srv/checkout", "-n", "site"],
            &["repo", "add", "--name=site", "/srv/checkout"],
        ] {
            assert_eq!(
                parse_words(words),
                Ok(Command::RepoAdd {
                    directory: Some(PathBuf::from("/srv/checkout")),
                    name: "site".to_owned()
                }),
                "{words:?}"
            );
        }
        assert_eq!(parse_words(&["repo", "list"]), Ok(Command::RepoList));
        assert_eq!(parse_words(&["repo", "ls"]), Ok(Command::RepoList));
        assert_eq!(
            parse_words(&["repo", "rm", "site", "gypaete"]),
            Ok(Command::RepoRemove(vec![
                "site".to_owned(),
                "gypaete".to_owned()
            ]))
        );

        for (words, repository) in [(&["project"][..], ""), (&["project", "app"], "app")] {
            assert_eq!(
                parse_words(words),
                Ok(Command::Project {
                    repository: repository.to_owned()
                })
            );
        }
        assert_eq!(
            parse_words(&["worktree", "list"]),
            Ok(Command::WorktreeList {
                repository: String::new()
            })
        );
        assert_eq!(
            parse_words(&["worktree", "ls", "gypaete"]),
            Ok(Command::WorktreeList {
                repository: "gypaete".to_owned()
            })
        );
        assert_eq!(
            parse_words(&["worktree", "remove", "fix", "feat-scroll"]),
            Ok(Command::WorktreeRemove {
                repository: String::new(),
                force: false,
                worktrees: vec!["fix".to_owned(), "feat-scroll".to_owned()],
            })
        );
        assert_eq!(
            parse_words(&["worktree", "rm", "-f", "fix", "-r", "gypaete", "--", "-odd"]),
            Ok(Command::WorktreeRemove {
                repository: "gypaete".to_owned(),
                force: true,
                worktrees: vec!["fix".to_owned(), "-odd".to_owned()],
            })
        );
    }

    #[test]
    fn a_session_is_proposed() {
        assert_eq!(
            parse_words(&["propose", "--to", "3", "Draw", "bones"]),
            Ok(Command::Propose {
                destination: Destination::Session("3".to_owned()),
                topic: String::new(),
                beside: false,
                now: false,
                choice: AgentChoice::default(),
                summary: "Draw bones".to_owned(),
            })
        );
        let with = |option: &str, choice: &[&str]| {
            parse_words(&[&["propose", option, "bones"], choice, &["Draw bones"]].concat())
        };
        let all = ["-a", "claude", "-m", "opus", "--effort=high"];
        for (option, destination) in [
            ("--name", Destination::New("bones".to_owned())),
            ("--in", Destination::Worktree("bones".to_owned())),
        ] {
            assert_eq!(
                with(option, &all),
                Ok(Command::Propose {
                    destination,
                    topic: String::new(),
                    beside: false,
                    now: false,
                    choice: AgentChoice {
                        agent: "claude".to_owned(),
                        model: "opus".to_owned(),
                        effort: "high".to_owned(),
                    },
                    summary: "Draw bones".to_owned(),
                })
            );
            // The user is to know what they start.
            assert!(with(option, &[]).is_err());
            assert!(with(option, &all[..4]).is_err());
            assert!(with(option, &all[2..]).is_err());
        }
        // The worktree of a topic is called as it is, unless it is said.
        let on = |options: &[&str]| match parse_words(
            &[&["propose"], options, &all, &["Draw"]].concat(),
        ) {
            Ok(Command::Propose {
                destination,
                topic,
                beside,
                ..
            }) => Ok((destination, topic, beside)),
            other => Err(format!("{other:?}")),
        };
        let new = |name: &str| Destination::New(name.to_owned());
        assert_eq!(
            on(&["--topic", "voice"]),
            Ok((new("voice"), "voice".to_owned(), false))
        );
        assert_eq!(
            on(&["-T", "voice", "-n", "speech", "--beside"]),
            Ok((new("speech"), "voice".to_owned(), true))
        );
        assert!(parse_words(&["propose", "--to", "3", "--topic", "voice", "Draw"]).is_err());
        assert!(parse_words(&["propose", "--to", "3", "--beside", "Draw"]).is_err());
        let now = parse_words(&["propose", "--to", "3", "--now", "Draw"]);
        assert!(
            matches!(now, Ok(Command::Propose { now: true, .. })),
            "{now:?}"
        );
        assert!(on(&["-T", "voice", "--now"]).is_err());
        assert_eq!(parse_words(&["propose"]), Ok(Command::Elsewhere));
        assert!(parse_words(&["propose", "--to", "3", "--name", "bones", "Draw"]).is_err());
        assert!(parse_words(&["propose", "--to", "3", "-m", "opus", "Draw"]).is_err());
        assert!(parse_words(&["propose", "Draw bones"]).is_err());
        assert!(parse_words(&["propose", "--name", "bones"]).is_err());
    }

    #[test]
    fn a_worktree_is_said_to_be_ready() {
        let ready = |directory: Option<&str>, undo, summary: &str| {
            Ok(Command::Ready {
                directory: directory.map(PathBuf::from),
                undo,
                summary: summary.to_owned(),
                answers: Vec::new(),
            })
        };
        assert_eq!(parse_words(&["ready"]), ready(None, false, ""));
        assert_eq!(
            parse_words(&["ready", "the wheel scrolls"]),
            ready(None, false, "the wheel scrolls")
        );
        assert_eq!(
            parse_words(&["ready", "-C", "/srv/fix", "the", "wheel", "--", "--undo"]),
            ready(Some("/srv/fix"), false, "the wheel --undo")
        );
        assert_eq!(parse_words(&["ready", "--undo"]), ready(None, true, ""));
        assert_eq!(parse_words(&["ready", "--help"]), Ok(Command::ReadyHelp));
        assert_eq!(
            parse_words(&[
                "ready",
                "the wheel scrolls",
                "--answer",
                "2",
                "It is what terminals do.",
                "--answer=#4",
                "Asked so.",
            ]),
            Ok(Command::Ready {
                directory: None,
                undo: false,
                summary: "the wheel scrolls".to_owned(),
                answers: vec![
                    (2, "It is what terminals do.".to_owned()),
                    (4, "Asked so.".to_owned()),
                ],
            })
        );
        for (words, message) in [
            (
                &["ready", "--answer", "two", "why"][..],
                "--answer expects the number",
            ),
            (&["ready", "--answer", "2"], "--answer expects a value"),
            (&["ready", "--answer", "2", " "], "--answer 2 expects why"),
            (
                &["ready", "--undo", "--answer", "2", "why"],
                "no answer with --undo",
            ),
        ] {
            let error = parse_words(words).expect_err("refused");
            assert!(error.contains(message), "{error}");
        }
        assert_eq!(parse_words(&["reviewed"]), Ok(Command::Reviewed));
        assert_eq!(parse_words(&["foreseen"]), Ok(Command::Foreseen));
        assert!(parse_words(&["foreseen", "a.rs"]).is_err());
        assert_eq!(
            parse_words(&["reviewed", "--help"]),
            Ok(Command::ReviewedHelp)
        );
        assert_eq!(
            parse_words(&["repo", "review", "gypaete", "off"]),
            Ok(Command::RepoReview {
                repository: "gypaete".to_owned(),
                on: false,
            })
        );
        assert!(parse_words(&["repo", "review", "gypaete"]).is_err());
        assert_eq!(
            parse_words(&["repo", "pull-requests", "gypaete", "on"]),
            Ok(Command::RepoPullRequests {
                repository: "gypaete".to_owned(),
                on: true,
            })
        );
        assert_eq!(
            parse_words(&["repo", "join", "gypaete", "desktop"]),
            Ok(Command::RepoJoin {
                repository: "gypaete".to_owned(),
                computer: "desktop".to_owned(),
            })
        );
        assert!(parse_words(&["repo", "join", "gypaete"]).is_err());
    }

    #[test]
    fn mistakes_are_explained() {
        for (words, message) in [
            (&[][..], "a command is expected"),
            (&["frobnicate"], "\"frobnicate\" is not a command"),
            (&["list", "all"], "list takes no argument, got \"all\""),
            (&["attach"], "attach expects one session"),
            (&["attach", "1", "2"], "attach expects one session"),
            (&["close"], "close expects one session or more"),
            (&["new", "--name"], "--name expects a value"),
            (&["new", "--bogus"], "new has no option --bogus"),
            (&["new", "--"], "a program is expected after --"),
            (
                &["new", "claude"],
                "unexpected argument \"claude\"; a program is given after --",
            ),
            (&["new", "--detached=yes"], "--detached takes no value"),
            (
                &["new", "-r", "app"],
                "--repository only goes with --worktree",
            ),
            (
                &["new", "--base", "main"],
                "--base only goes with --worktree",
            ),
            (&["new", "-w"], "-w expects a value"),
            (
                &["new", "--conversation", "--", "claude"],
                "--conversation only goes with --detached: the window shows it",
            ),
            (
                &["repo"],
                "repo expects a command: add, list, remove, review, pull-requests or join",
            ),
            (
                &["repo", "forget"],
                "repo has no command \"forget\": it has add, list, remove, review, pull-requests and join",
            ),
            (
                &["repo", "add", "a", "b"],
                "repo add expects one directory at most",
            ),
            (
                &["repo", "add", "--force"],
                "repo add has no option --force",
            ),
            (
                &["repo", "list", "all"],
                "repo list takes no argument, got \"all\"",
            ),
            (
                &["repo", "remove"],
                "repo remove expects one repository or more",
            ),
            (&["worktree"], "worktree expects a command: list or remove"),
            (
                &["worktree", "add"],
                "worktree has no command \"add\": it has list and remove",
            ),
            (
                &["project", "a", "b"],
                "project expects one repository at most",
            ),
            (
                &["worktree", "list", "a", "b"],
                "worktree list expects one repository at most",
            ),
            (
                &["worktree", "remove", "-f"],
                "worktree remove expects one worktree or more",
            ),
            (
                &["worktree", "remove", "--all", "x"],
                "worktree remove has no option --all",
            ),
            (&["ready", "--force"], "ready has no option --force"),
            (&["ready", "--cwd"], "--cwd expects a value"),
            (
                &["ready", "--undo", "the wheel"],
                "ready takes no summary and no answer with --undo",
            ),
            (
                &["worktree", "remove", "--force=1", "x"],
                "--force takes no value",
            ),
        ] {
            assert_eq!(parse_words(words), Err(message.to_owned()), "{words:?}");
        }
    }
}
