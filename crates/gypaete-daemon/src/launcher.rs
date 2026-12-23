//! Starting the host process of a new session.

use std::ffi::OsString;
use std::fmt;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use gypaete_host::HostConfig;
use gypaete_proto::local::{READY_LINE, REPOSITORY_VARIABLE, WORKTREE_VARIABLE};

/// A session to start.
#[derive(Clone, Debug)]
pub struct Launch {
    /// `config.command.cwd` is where the program starts, and
    /// `config.command.env` holds the variables of the session, which are
    /// added to `env` and win over it.
    pub config: HostConfig,
    /// The complete environment of the program; `None` for the daemon's own.
    pub env: Option<Vec<(OsString, OsString)>>,
}

/// Starts session hosts. The daemon is given one, so that tests can run
/// hosts without a second program.
pub trait HostLauncher: Send + Sync + 'static {
    /// Starts a host and returns once it accepts connections on its socket.
    /// The error is a sentence for the user who asked for the session.
    fn launch(&self, launch: Launch) -> Result<(), String>;
}

/// Starts each host as a process that outlives the daemon: `program host`
/// followed by the arguments of [`HostConfig::to_args`].
///
/// The host answers on its standard output with one line: [`READY_LINE`]
/// once it accepts connections, or the reason why it cannot start. What it
/// logs goes where the daemon's own log goes.
#[derive(Clone, Debug)]
pub struct ProcessLauncher {
    /// The `gypaete` binary.
    pub program: PathBuf,
}

impl HostLauncher for ProcessLauncher {
    fn launch(&self, launch: Launch) -> Result<(), String> {
        let mut command = Command::new(&self.program);
        command
            .arg("host")
            .args(launch.config.to_args())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            // A group of its own: a Ctrl+C typed in the terminal a daemon
            // was started from must not reach the hosts.
            .process_group(0);
        if let Some(cwd) = &launch.config.command.cwd {
            command.current_dir(cwd);
        }
        if let Some(env) = launch.env {
            command.env_clear().envs(env);
        }
        // A daemon that was started from a session was told where that
        // session is. The sessions it starts are not there: where each one
        // is comes with its own variables, just below, or not at all.
        command
            .env_remove(REPOSITORY_VARIABLE)
            .env_remove(WORKTREE_VARIABLE);
        // The environment is not an argument of the host: the variables of
        // the session are given to the host process, and the program
        // inherits them.
        command.envs(
            launch
                .config
                .command
                .env
                .iter()
                .map(|(name, value)| (name, value)),
        );

        let mut child = command.spawn().map_err(|error| {
            format!(
                "failed to start the session host {}: {error}",
                self.program.display()
            )
        })?;
        let Some(stdout) = child.stdout.take() else {
            return Err("failed to reach the session host".to_owned());
        };

        // The host says that it is ready or why it cannot be, or ends
        // without a word.
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let result = match line.trim() {
            READY_LINE => Ok(()),
            "" => Err("the session host stopped before it was ready".to_owned()),
            reason => Err(reason.to_owned()),
        };

        // Nobody else will collect the exit status of a host that ends while
        // this daemon runs. A host that outlives it is adopted by the system.
        let _ = thread::Builder::new()
            .name("gypaete-host-reaper".to_owned())
            .spawn(move || {
                let _ = child.wait();
            });
        result
    }
}

/// Runs each host on a thread of the current process. For tests: such hosts
/// end with the process, so nothing survives it.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThreadLauncher;

impl HostLauncher for ThreadLauncher {
    fn launch(&self, launch: Launch) -> Result<(), String> {
        let mut config = launch.config;
        // A thread shares the environment of the process: the variables of
        // the session are added to it rather than replacing it.
        let mut env = launch.env.unwrap_or_default();
        // For the same reason a variable cannot be taken away. Those that
        // say where a session is are set to nothing for one that is not
        // told: the process may itself run in a session.
        for name in [REPOSITORY_VARIABLE, WORKTREE_VARIABLE] {
            env.push((name.into(), OsString::new()));
        }
        env.append(&mut config.command.env);
        config.command.env = env;

        let (ready, is_ready) = mpsc::channel();
        let (failed, failure) = mpsc::channel();
        thread::Builder::new()
            .name("gypaete-host".to_owned())
            .spawn(move || {
                let served = gypaete_host::serve(config, move |_| {
                    let _ = ready.send(());
                });
                if let Err(error) = served {
                    let _ = failed.send(Report(&error).to_string());
                }
            })
            .map_err(|error| format!("failed to start a thread for the session: {error}"))?;

        // `ready` is dropped without a message when the host fails first.
        match is_ready.recv() {
            Ok(()) => Ok(()),
            Err(_) => Err(failure
                .recv()
                .unwrap_or_else(|_| "the session host stopped before it was ready".to_owned())),
        }
    }
}

/// An error with its causes, on one line: "this failed: because of that".
pub struct Report<'a>(pub &'a dyn std::error::Error);

impl fmt::Debug for Report<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Report<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut source = self.0.source();
        while let Some(cause) = source {
            write!(f, ": {cause}")?;
            source = cause.source();
        }
        Ok(())
    }
}
