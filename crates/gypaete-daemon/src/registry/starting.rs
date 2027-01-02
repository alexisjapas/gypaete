//! The sessions that are started, new ones or again.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use gypaete_agents::{Agent, Start};
use gypaete_host::{Asked, Conversing, HostConfig};
use gypaete_proto::local::{
    REPOSITORY_VARIABLE, RUNTIME_DIR_VARIABLE, SESSION_VARIABLE, WORKTREE_VARIABLE,
};
use gypaete_proto::{
    AgentEvent, CreateSession, ErrorCode, ErrorReply, HostRequest, InWorktree, MAIN_WORKING_TREE,
    ServerReply, SessionId, StartSession, Status, SwitchSession,
};
use gypaete_term::pty::Command;
use gypaete_term::{EmulatorConfig, Palette};

use crate::connection::{HostLink, HostReader, connect_host};
use crate::environment::About;
use crate::launcher::{HostLauncher, Launch, Report};
use crate::others::Refresher;
use crate::records::Record;
use crate::repositories::{Pending, Repositories};
use crate::trust::Trust;

use super::{Event, Registry, Request};

/// The environment a client gives, as a program is given it. `None` for that
/// of the daemon, when it gives none.
pub(super) fn environ(env: Vec<(String, String)>) -> Option<Vec<(OsString, OsString)>> {
    let env = env.into_iter();
    let env: Vec<_> = env
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    (!env.is_empty()).then_some(env)
}

impl Registry {
    /// Starts a session. With `fresh`, never in a worktree that is there
    /// already: a new one gets a name nothing has. Returns whether it is on
    /// its way: when it is not, whoever asked was told.
    pub(super) fn create(&mut self, request: Request, create: CreateSession, fresh: bool) -> bool {
        let cwd = if create.cwd.is_empty() {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| OsString::from("/")))
        } else {
            PathBuf::from(&create.cwd)
        };
        if !cwd.is_absolute() {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("{:?} is not an absolute path", create.cwd),
            );
            return false;
        }
        let agent = match Agent::resolve(&create.agent, &create.program) {
            Ok(agent) => agent,
            Err(name) => {
                let known: Vec<&str> = Agent::ALL.iter().map(|agent| agent.name()).collect();
                self.fail(
                    request,
                    ErrorCode::Invalid,
                    format!(
                        "{name:?} is not an agent this daemon knows: it knows {}",
                        known.join(", ")
                    ),
                );
                return false;
            }
        };
        let can_converse =
            agent.is_some_and(|agent| agent.converses() && agent.talks_until_left(&create.args));
        if create.conversation && !can_converse {
            self.fail(
                request,
                ErrorCode::Invalid,
                "this agent cannot be run without its terminal, or not with these arguments",
            );
            return false;
        }
        // An agent that is named without a program is started under its own
        // name.
        let program = match agent {
            Some(agent) if create.program.is_empty() => agent.name().to_owned(),
            _ => create.program,
        };

        let id = match self.allocate_id() {
            Ok(id) => id,
            Err(message) => {
                self.fail(request, ErrorCode::Failed, message);
                return false;
            }
        };
        if !create.topic.is_empty() && !gypaete_topics::is_name(&create.topic) {
            let why = format!("{:?} cannot be the name of a topic", create.topic);
            self.fail(request, ErrorCode::Invalid, why);
            return false;
        }
        // What a worktree is not to be removed under, until the session is
        // there to tell where it runs.
        let pending = Pending {
            cwd: cwd.to_string_lossy().into_owned(),
            branch: create.worktree.as_ref().map(|asked| asked.branch.clone()),
            topic: create.worktree.as_ref().map_or_else(String::new, |asked| {
                // As a proposal says it, to tell two starts on one topic.
                topic_in(&asked.repository, &create.topic)
            }),
        };
        let (Some(socket), Some(agent_dir)) = (
            self.directory.host_socket(&id),
            self.directory.agent_dir(&id),
        ) else {
            return false;
        };
        // Its terminal starts with nothing: not with what a session that
        // had the identifier before a restart of the machine left there.
        self.records.forget_terminal(&id);
        let conversation = create.conversation.then(|| Talking {
            trust: Arc::clone(&self.trust),
            trusted: create.trusted,
            file: self.records.conversation_file(&id),
            from_terminal: false,
        });
        let terminal_file = self.records.terminal_file(&id);
        let session_env = self.session_env(&id);
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id,
                    name: create.name,
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program: (!program.is_empty()).then(|| program.into()),
                        args: create.args.into_iter().map(OsString::from).collect(),
                        cwd: Some(cwd),
                        env: session_env,
                    },
                    size: create.size,
                    cell_pixels: create.cell_pixels,
                    emulator: emulator(create.palette),
                    // The host says which build it is: it can be
                    // another than this daemon.
                    build: String::new(),
                    terminal_file,
                    conversation: None,
                },
                env: environ(create.env),
            },
            agent,
            agent_dir,
            worktree: create.worktree,
            topic: create.topic,
            conversation,
            setup: None,
            fresh,
            again: None,
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            refresher: self.mains.refresher(),
            program: self.program.clone(),
        };
        self.launch(request, pending, starting)
    }

    /// What runs in a session finds its way back with these: the hooks of
    /// an agent first of all.
    pub(super) fn session_env(&self, id: &SessionId) -> Vec<(OsString, OsString)> {
        vec![
            (SESSION_VARIABLE.into(), id.as_str().into()),
            (
                RUNTIME_DIR_VARIABLE.into(),
                self.directory.path().as_os_str().to_owned(),
            ),
        ]
    }

    /// Starts a session that is stopped: a new host for it, which shows
    /// what its terminal showed, and in it what the session ran.
    ///
    /// An agent goes on with its conversation and a shell is a new shell,
    /// both at once. Any other program, which would do again whatever it
    /// did, waits in the terminal for the user to say so.
    pub(super) fn start_again(&mut self, request: Request, id: &SessionId, start: StartSession) {
        self.start_again_as(request, id, start, false);
    }

    /// Has the conversation of an agent go on in its terminal, or without it
    /// (ADR 0072): its program ends, and is started again the other way.
    pub(super) fn switch(&mut self, request: Request, id: &SessionId, switch: SwitchSession) {
        let Some(record) = self.records.get(id) else {
            self.no_such_session(request, id);
            return;
        };
        let converses = Agent::from_name(&record.agent).is_some_and(Agent::converses);
        if !converses {
            self.fail(
                request,
                ErrorCode::Invalid,
                "this agent cannot be run without its terminal",
            );
            return;
        }
        let (already, cwd) = (record.converses, PathBuf::from(&record.cwd));
        let running = self.sessions.get(id);
        if already == switch.conversation && running.is_some() {
            let info = running.map(|session| session.info.clone());
            if let Some(info) = info {
                self.reply(request, ServerReply::Session(Box::new(info)));
            }
            return;
        }
        // What it does would be lost half done, and what it asks unanswered.
        let busy = running.is_some_and(|session| {
            let info = &session.info;
            info.exit.is_none()
                && (info.status == Status::Waiting
                    || info.status == Status::Working && !info.is_at_rest())
        });
        if busy || self.switching.iter().any(|(switched, _, _)| switched == id) {
            self.fail(
                request,
                ErrorCode::Failed,
                "the agent is at work: ask again once it is done, or stop it first",
            );
            return;
        }
        // Before its program ends: a refusal is to change nothing.
        if switch.conversation {
            let root = self.repositories.locate(&cwd).map(|place| place.root);
            let checked = self.trust.check(&root.unwrap_or(cwd), switch.trusted);
            if let Err(error) = checked {
                self.reply(request, ServerReply::Error(error));
                return;
            }
        }
        self.records
            .change(id, |record| record.converses = switch.conversation);
        if self.sessions.contains_key(id) {
            self.switching.push((id.clone(), request, switch.start));
            self.send_to_host(id, HostRequest::Close);
        } else {
            self.start_again_as(request, id, switch.start, true);
        }
    }

    /// The host of a session is gone: when that was for its agent to go on
    /// another way, it is started again. `closed` when the user closed it
    /// meanwhile.
    pub(super) fn switch_once_gone(&mut self, id: &SessionId, closed: bool) {
        let Some(index) = self
            .switching
            .iter()
            .position(|(switched, _, _)| switched == id)
        else {
            return;
        };
        let (_, request, start) = self.switching.remove(index);
        if closed {
            self.no_such_session(request, id);
            return;
        }
        self.start_again_as(request, id, start, true);
    }

    /// [`Self::start_again`]. `switched` for an agent that goes on in its
    /// terminal, or without the one it was in.
    fn start_again_as(
        &mut self,
        request: Request,
        id: &SessionId,
        start: StartSession,
        switched: bool,
    ) {
        // Asked of a session that runs, by whoever did not see it start:
        // it is started, which is what was wanted.
        if let Some(session) = self.sessions.get(id) {
            let info = session.info.clone();
            self.reply(request, ServerReply::Session(Box::new(info)));
            return;
        }
        // Asked twice: one host is started, and both are answered.
        if let Some((_, waiting)) = self.resuming.iter_mut().find(|(resumed, _)| resumed == id) {
            waiting.push(request);
            return;
        }
        let Some(record) = self.records.get(id).cloned() else {
            self.no_such_session(request, id);
            return;
        };
        let (Some(socket), Some(agent_dir)) =
            (self.directory.host_socket(id), self.directory.agent_dir(id))
        else {
            self.no_such_session(request, id);
            return;
        };

        // Whether a worktree could be set up is of the run before: what
        // runs now is the program.
        if let Some(noted) = self.directory.setup_failed(id) {
            let _ = std::fs::remove_file(noted);
        }

        // An agent this version does not know is a program like another.
        let agent = (!record.agent.is_empty())
            .then(|| Agent::resolve(&record.agent, "").ok().flatten())
            .flatten();
        let conversation = (record.converses && agent.is_some()).then(|| Talking {
            trust: Arc::clone(&self.trust),
            trusted: false,
            file: self.records.conversation_file(id),
            // Where nothing was said, nothing went on.
            from_terminal: switched && !record.conversation.is_empty(),
        });
        // An agent that never said which conversation it is in is started
        // as it was asked: with its first request, if it was given one.
        // Without its terminal there is nowhere to ask, and nothing that the
        // user does not see.
        let at_once = record.shell
            || switched
            || conversation.is_some()
            || (agent.is_some() && (!record.conversation.is_empty() || record.args.is_empty()));
        let program =
            (!record.shell && !record.program.is_empty()).then(|| (&record.program).into());
        let pending = Pending {
            cwd: record.cwd.clone(),
            branch: None,
            topic: String::new(),
        };
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id: id.clone(),
                    name: record.name.clone(),
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program,
                        args: record.args.iter().map(OsString::from).collect(),
                        cwd: Some(PathBuf::from(&record.cwd)),
                        env: self.session_env(id),
                    },
                    size: start.size,
                    cell_pixels: start.cell_pixels,
                    emulator: emulator(start.palette),
                    build: String::new(),
                    terminal_file: self.records.terminal_file(id),
                    conversation: None,
                },
                // The environment is that of whoever starts the session
                // now: the one it first had is not kept.
                env: environ(start.env),
            },
            agent,
            agent_dir,
            // Where it runs is there already, set up as it was.
            worktree: None,
            topic: String::new(),
            conversation,
            setup: None,
            fresh: false,
            again: Some(Again {
                record,
                wait: !at_once,
            }),
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            refresher: self.mains.refresher(),
            program: self.program.clone(),
        };
        self.resuming.push((id.clone(), vec![request]));
        if !self.launch(request, pending, starting) {
            self.resumed(|session, _| session == id);
        }
    }

    /// The requests that wait for a stopped session to run, which is then
    /// no longer being started: the first one that `is_it` holds for.
    pub(super) fn resumed(
        &mut self,
        is_it: impl Fn(&SessionId, &[Request]) -> bool,
    ) -> Option<Vec<Request>> {
        let index = self
            .resuming
            .iter()
            .position(|(session, waiting)| is_it(session, waiting))?;
        Some(self.resuming.remove(index).1)
    }

    /// Starts a host away from this thread, which hears how it went with
    /// an event. Returns whether it is on its way: when it is not, whoever
    /// asked was told.
    pub(super) fn launch(
        &mut self,
        request: Request,
        pending: Pending,
        starting: Starting,
    ) -> bool {
        // Starting a program takes time the other sessions must not wait
        // for, and creating a worktree for it even more: it happens on a
        // thread, which reports back with an event.
        let events = self.events.clone();
        let id = starting.launch.config.id.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-launch".to_owned())
            .spawn(move || {
                // A worktree that was made for the session is there whether
                // the session then starts or not.
                let made = || {
                    let _ = events.send(Event::WorktreesChanged);
                };
                match starting.start(made) {
                    Ok((host, reader, record)) => {
                        // The session first, then what its host says of it.
                        let ready = Event::HostReady {
                            host,
                            creator: request,
                            record: Box::new(record),
                        };
                        if events.send(ready).is_ok() {
                            reader.start(&events);
                        }
                    }
                    Err(error) => {
                        let _ = events.send(Event::LaunchFailed {
                            creator: request,
                            error,
                        });
                    }
                }
            });
        match spawned {
            // Until that thread says how it went.
            Ok(_) => {
                self.starting.push((request, id, pending));
                true
            }
            Err(error) => {
                self.fail(
                    request,
                    ErrorCode::Failed,
                    format!("failed to start a thread for the session: {error}"),
                );
                false
            }
        }
    }

    /// Notes that the session a request asked for is no longer being
    /// started: it runs, or it never will. Returns which session it is.
    pub(super) fn started(&mut self, creator: Request) -> Option<SessionId> {
        let index = self
            .starting
            .iter()
            .position(|(request, _, _)| *request == creator)?;
        Some(self.starting.remove(index).1)
    }

    /// What the agent of a session reported while the session was being
    /// started, in the order it did.
    pub(super) fn take_early(&mut self, id: &SessionId) -> Vec<(Request, AgentEvent)> {
        let (of_it, others) = std::mem::take(&mut self.early)
            .into_iter()
            .partition(|(session, _, _)| session == id);
        self.early = others;
        of_it
            .into_iter()
            .map(|(_, request, event)| (request, event))
            .collect()
    }

    /// Returns an identifier that no session of this directory ever had.
    ///
    /// Identifiers are small numbers, convenient to type. The next one is
    /// kept in a file, so that a restarted daemon does not hand out again the
    /// identifier of a session that was closed under its predecessor.
    pub(super) fn allocate_id(&mut self) -> Result<SessionId, String> {
        let path = self.directory.session_counter();
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(1);
        // Never below a session that is running, whatever the file says,
        // nor below one that is stopped: the file goes when the machine is
        // restarted, and what is kept of the sessions does not. Nor below
        // one that asked something, which its answer still goes to.
        let highest = self
            .sessions
            .keys()
            .filter_map(|id| id.as_str().parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            .max(self.records.highest())
            .max(self.questions.highest_session());
        let next = stored.max(highest + 1);
        std::fs::write(&path, (next + 1).to_string())
            .map_err(|error| format!("failed to write {}: {error}", path.display()))?;
        Ok(SessionId::new(next.to_string()))
    }
}

/// A session about to start, with what it takes to start it away from the
/// thread that owns the state.
pub(super) struct Starting {
    /// `config.command` holds what was asked for: the program, its
    /// arguments, and the directory the request came with.
    pub(super) launch: Launch,
    pub(super) agent: Option<Agent>,
    /// Where what the agent is started with is written.
    pub(super) agent_dir: PathBuf,
    pub(super) worktree: Option<InWorktree>,
    /// The topic the agent is started on, by its name, or nothing.
    pub(super) topic: String,
    /// The agent is started without its terminal.
    pub(super) conversation: Option<Talking>,
    /// The script that sets up the directory it starts in, when that was just
    /// made for it.
    pub(super) setup: Option<PathBuf>,
    /// That worktree is to be a new one: it gets another name than the one
    /// that is asked for when something has it.
    pub(super) fresh: bool,
    /// For a session that was stopped: what it is started again from.
    pub(super) again: Option<Again>,
    /// The number of the connection to the host.
    pub(super) link: u64,
    pub(super) launcher: Arc<dyn HostLauncher>,
    pub(super) repositories: Arc<Repositories>,
    /// Has the main branches of the other computers asked for again, before
    /// a worktree is made from the ones here.
    pub(super) refresher: Refresher,
    /// The `gypaete` program.
    pub(super) program: PathBuf,
}

/// What it takes to start an agent without its terminal (ADR 0072).
pub(super) struct Talking {
    trust: Arc<Trust>,
    /// The user says now that they trust what is where it starts.
    trusted: bool,
    /// Where the conversation is kept.
    file: Option<PathBuf>,
    from_terminal: bool,
}

/// What a session that was stopped is started again from.
pub(super) struct Again {
    /// What was kept of it.
    record: Record,
    /// Its program is not run again before the user says so, in the
    /// terminal of the session: `gypaete run-again` asks, then becomes the
    /// program.
    wait: bool,
}

impl Starting {
    /// Starts the host of the session and connects to it. `made` is called
    /// if a worktree had to be created for it. Returns what to keep of the
    /// session with the host.
    fn start(self, made: impl FnOnce()) -> Result<(HostLink, HostReader, Record), ErrorReply> {
        let Self {
            mut launch,
            agent,
            agent_dir,
            worktree,
            topic,
            conversation,
            mut setup,
            fresh,
            again,
            link,
            launcher,
            repositories,
            refresher,
            program,
        } = self;
        let failed = |message: String| ErrorReply::new(ErrorCode::Failed, message);
        // A session can be stopped as far as the daemon knows and have a
        // host all the same: one the daemon lost its connection to. That
        // host is the session, and is found again rather than doubled.
        if let Some(again) = &again {
            let socket = &launch.config.socket;
            match connect_host(socket, link) {
                Ok((host, reader)) if host.info.id == launch.config.id => {
                    return Ok((host, reader, again.record.clone()));
                }
                Ok((host, _)) => {
                    let other = host.info.id.clone();
                    host.close();
                    return Err(failed(format!(
                        "the host on {} says it runs session {other}",
                        socket.display()
                    )));
                }
                // Nobody listens: what a host that was killed left behind.
                Err(error) if error.is_stale() => {
                    let _ = std::fs::remove_file(socket);
                }
                Err(error) => {
                    return Err(failed(format!(
                        "the host of the session still runs, and cannot be reached: {}",
                        Report(&error)
                    )));
                }
            }
        }
        let command = &mut launch.config.command;
        let asked = Asked {
            program: command.program.clone(),
            args: command.args.clone(),
        };
        let shell = asked.program.is_none();
        let directory = command.cwd.clone().unwrap_or_default();

        // Before anything is made for it. A worktree has the files of its
        // repository.
        if let Some(talking) = &conversation {
            let root = match &worktree {
                Some(wanted) => Some(
                    repositories
                        .resolve(&wanted.repository, Some(&directory))?
                        .path,
                ),
                None => repositories.locate(&directory).map(|place| place.root),
            };
            talking
                .trust
                .check(root.as_deref().unwrap_or(&directory), talking.trusted)?;
        }

        // Where the session works: the worktree that was asked for, which
        // is created if need be, or wherever its directory happens to be.
        let place = match &worktree {
            Some(wanted) => {
                if wanted.base.is_empty() || wanted.base == MAIN_WORKING_TREE {
                    refresher.wait();
                }
                let entered = if fresh {
                    repositories.enter_new(wanted, &directory)?
                } else {
                    repositories.enter(wanted, &directory)?
                };
                if entered.created {
                    made();
                }
                setup = entered.setup;
                command.cwd = Some(entered.place.path.clone());
                Some(entered.place)
            }
            None => repositories.locate(&directory),
        };
        // Said here: of a directory that is not there, the system only says
        // that something is missing, and that would be told of the host.
        if let Some(cwd) = &command.cwd
            && !cwd.is_dir()
        {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!("{} is not a directory", cwd.display()),
            ));
        }
        // Whoever asked for the session may itself run in a session, and
        // have been told where that one is: this is said anew for each
        // session, or not at all.
        if let Some(env) = &mut launch.env {
            env.retain(|(name, _)| name != REPOSITORY_VARIABLE && name != WORKTREE_VARIABLE);
        }
        let attached = place.as_ref().is_some_and(|place| place.root != place.path);
        // The worktree is for that topic, whatever it is called.
        if let Some(place) = place.as_ref().filter(|_| attached && !topic.is_empty())
            && let Err(error) = repositories.started_on.set(&place.path, &topic)
        {
            log::warn!("{}", error.message);
        }
        let command = &mut launch.config.command;
        if let Some(place) = place {
            command.env.extend([
                (REPOSITORY_VARIABLE.into(), place.root.into_os_string()),
                (WORKTREE_VARIABLE.into(), place.path.into_os_string()),
            ]);
            launch.config.repository = place.repository;
            launch.config.worktree = place.worktree;
        }
        let command = &mut launch.config.command;

        // An agent is started with what makes it report its status.
        if let Some(agent) = agent {
            let args: Vec<String> = command
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let start = Start {
                args: &args,
                cwd: command.cwd.as_deref().unwrap_or(&directory),
                dir: &agent_dir,
                hook_program: &program,
                // The one a session that is started again was in: the
                // agent goes on with it instead of starting another.
                conversation: again
                    .as_ref()
                    .map_or("", |again| again.record.conversation.as_str()),
            };
            let prepared = match conversation {
                Some(talking) => agent
                    .prepare_conversation(start)
                    .ok_or_else(|| failed("this agent has no way without its terminal".to_owned()))?
                    .map(|prepared| {
                        launch.config.conversation = Some(Conversing {
                            first: prepared.first,
                            file: talking.file,
                            from_terminal: talking.from_terminal,
                        });
                        prepared.args
                    }),
                None => agent.prepare(start),
            }
            .map_err(|error| failed(Report(&error).to_string()))?;
            command.args = prepared.into_iter().map(OsString::from).collect();
            launch.config.agent = agent.name().to_owned();
        }
        let command = &mut launch.config.command;

        // What it is started with when whoever asked says nothing of it.
        let own_env: Vec<(OsString, OsString)> = match &launch.env {
            Some(_) => Vec::new(),
            None => std::env::vars_os().collect(),
        };
        let needs_environment = About {
            directory: command.cwd.as_deref().unwrap_or(&directory),
            env: launch.env.as_deref().unwrap_or(&own_env),
            shell,
            attached,
        }
        .has_an_environment_to_load();

        // A worktree that was just created is set up before anything runs
        // in it: `gypaete after-setup` runs the script of its repository in
        // the terminal of the session, then becomes the program.
        if let Some(setup) = setup {
            let mut args: Vec<OsString> =
                vec!["after-setup".into(), setup.into_os_string(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        } else if again.as_ref().is_some_and(|again| again.wait) {
            // A program that is run again does again whatever it did: not
            // before the user says so. `gypaete run-again` asks in the
            // terminal of the session, then becomes the program.
            let mut args: Vec<OsString> = vec!["run-again".into(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        } else if needs_environment {
            // What the project is worked on with is not in the environment
            // of whoever asked for the session: `gypaete with-environment`
            // loads it in the terminal of the session, then becomes the
            // program. The two above do it too, after what they are for.
            let mut args: Vec<OsString> = vec!["with-environment".into(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        }
        // The session is described by what was asked for.
        if command.program != asked.program || command.args != asked.args {
            launch.config.asked = Some(asked);
        }

        let socket = launch.config.socket.clone();
        launcher.launch(launch).map_err(failed)?;
        let (host, reader) =
            connect_host(&socket, link).map_err(|error| failed(Report(&error).to_string()))?;
        // What the host says of the session is what was asked for, and
        // where it ended up running.
        let info = &host.info;
        let record = Record {
            id: info.id.clone(),
            name: info.name.clone(),
            program: info.program.clone(),
            args: info.args.clone(),
            shell,
            // Its program has not said yet: the one a session that is
            // started again had is that of what ran before.
            title: info.title.clone(),
            agent: info.agent.clone(),
            conversation: again
                .as_ref()
                .map(|again| again.record.conversation.clone())
                .unwrap_or_default(),
            converses: info.conversation,
            cwd: info.cwd.clone(),
            repository: info.repository.clone(),
            worktree: info.worktree.clone(),
            // A session was created when it first was.
            created_unix_ms: again
                .map_or(info.created_unix_ms, |again| again.record.created_unix_ms),
        };
        Ok((host, reader, record))
    }
}

/// A topic of a repository in one text, for what is being started. Nothing for
/// no topic.
pub(super) fn topic_in(repository: &str, topic: &str) -> String {
    match topic {
        "" => String::new(),
        topic => format!("{repository}:{topic}"),
    }
}

/// The settings of the terminal of a session that is started by a client
/// with these colors.
pub(super) fn emulator(palette: Option<Palette>) -> EmulatorConfig {
    let settings = EmulatorConfig::default();
    EmulatorConfig {
        palette: palette.unwrap_or_else(|| settings.palette.clone()),
        ..settings
    }
}
