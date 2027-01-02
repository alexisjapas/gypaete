//! Gypaete desktop application.
//!
//! One window on the sessions of the daemon: their list, and the terminal
//! of one of them. The sessions do not live here. This application draws
//! them and passes on what is typed; closing it ends none of them.

mod changes;
mod choice;
mod cli;
mod comments;
mod computers;
mod dictated;
mod drafts;
mod drawn;
mod environment;
mod feast;
mod gaze;
mod left;
mod marble;
mod marks;
mod menu;
mod metrics;
mod pages;
mod panel;
mod places;
mod prose;
mod pull_request;
mod replies;
mod review;
mod settings;
mod spine;
mod split;
mod status;
mod task_prompt;
mod terminal_element;
mod terminal_view;
mod text_box;
mod theme;
mod tried;
mod voices;
#[cfg(test)]
mod window_tests;
mod workspace;
mod zoom;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context as _, anyhow};
use gpui::{App, AppContext as _, TitlebarOptions, WindowOptions, size};
use gypaete_client::{
    ClientError, OwnProgram, RuntimeDir, WindowSocket, daemon_program, data_dir_from_env,
    settings_file, software, start_tray, tray_program, voice_program,
};

use crate::cli::{Invocation, Options};
use crate::metrics::Metrics;
use crate::workspace::{Connector, Reopen, WINDOW_TITLE, Workspace};

/// Application identifier: the Wayland app id and the X11 window class.
const APP_ID: &str = "gypaete";

/// What the system calls the application, in its notifications for one.
const APP_NAME: &str = "Gypaete";

/// Where the window leaves the reason it gave up, for whoever runs the
/// event loop to report once the application has quit.
pub(crate) type Failure = Arc<Mutex<Option<String>>>;

/// An error with its causes, on one line: "this failed: because of that".
pub(crate) fn describe(error: &dyn std::error::Error) -> String {
    let mut description = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        description.push_str(": ");
        description.push_str(&cause.to_string());
        source = cause.source();
    }
    description
}

/// Why a daemon that is too old for what it was asked did not do it: `here`
/// for the one of this computer, which the user can restart, and for
/// another computer which Gypaete it has and that it is to be updated.
pub(crate) fn too_old(error: &gypaete_client::ClientError, here: &str) -> String {
    match error {
        gypaete_client::ClientError::UnknownThere { .. } => describe(error),
        _ => here.to_owned(),
    }
}

fn main() -> ExitCode {
    software::built_from(option_env!("GYPAETE_COMMIT"));
    let options = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Invocation::Run(options)) => options,
        Ok(Invocation::Help) => {
            println!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Invocation::Version) => {
            println!("{}", software::named("gypaete-desktop"));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("gypaete-desktop: {message}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    logger::init();

    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gypaete-desktop: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// How this window opens again when another build took its place: by
/// starting what is now where it was started from, if that is another
/// build, on the session it shows.
fn reopener(own: OwnProgram, no_tray: bool) -> Reopen {
    Reopen::new(move |session| {
        if !own.was_replaced() {
            return false;
        }
        let mut command = std::process::Command::new(own.path());
        if no_tray {
            command.arg("--no-tray");
        }
        if let Some(session) = session {
            command.arg("--session").arg(session.to_string());
        }
        // Without the libraries that were added for this build of the
        // window: the next one is given its own.
        command.env_clear().envs(environment::for_a_session());
        match command.spawn() {
            Ok(mut window) => {
                // This process ends first; until then nothing is left
                // behind if the other one does.
                let _ = std::thread::Builder::new()
                    .name("gypaete-window-reaper".to_owned())
                    .spawn(move || {
                        let _ = window.wait();
                    });
                true
            }
            Err(error) => {
                log::warn!("cannot open {}: {error}", own.path().display());
                false
            }
        }
    })
}

fn run(options: Options) -> anyhow::Result<()> {
    // Before another build can be installed where this one was started
    // from.
    let own = OwnProgram::at_start();
    let tray = tray_program(own.as_ref());
    // Before the window opens: without a daemon there is nothing to show,
    // and the reason belongs where this was started from.
    let connector = Connector {
        runtime_dir: RuntimeDir::from_env(),
        daemon_program: Some(daemon_program()),
        starts_daemon: true,
        reopen: own.map(|own| reopener(own, options.no_tray)),
        agents_path: None,
        voice_program: voice_program(),
    };
    let connection = connector.connect().map_err(|error| {
        let hint = match &error {
            ClientError::Start { .. } => {
                "; the `gypaete` program must be next to this one, on the PATH, \
                 or named by GYPAETE_BIN"
            }
            _ => "",
        };
        anyhow!("{}{hint}", describe(&error))
    })?;

    // The icon of the notification area goes with the window: the first
    // window starts it, and it stays when the window is closed. One that is
    // there already stays, and becomes the build of this window if it was
    // another. A measurement needs none.
    if !options.no_tray && options.bench_typing.is_none() {
        // Without the libraries that were added for the window alone.
        let environment = Some(environment::for_a_session());
        if let Err(error) = start_tray(&tray, &connector.runtime_dir, environment) {
            log::info!(
                "no icon in the notification area: {}: {error}",
                tray.display()
            );
        }
    }

    // How the icon knows of this window and of what is looked at in it, and
    // asks it to hide or to show a session. It is no more once the
    // application has quit: how the window was left is written by then, and
    // the icon can open the next one.
    let socket = Rc::new(RefCell::new(None));
    let opened = Rc::clone(&socket);
    // A measurement is not a window to hide.
    let is_asked = options.bench_typing.is_none();
    let directory = connector.runtime_dir.clone();

    let failure = Failure::default();
    let window_failure = failure.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        // Before any window or notification: it is who they come from.
        cx.set_app_identity(APP_ID, APP_NAME);
        theme::install(Some(data_dir_from_env().join("theme")), cx);
        panel::install(data_dir_from_env().join("list"), cx);
        settings::install(Some(settings_file()), cx);
        left::install(data_dir_from_env().join("window.json"), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let window_options = WindowOptions {
            window_bounds: Some(left::kept(cx).bounds(size(gpui::px(1240.), gpui::px(660.)), cx)),
            window_decorations: Some(settings::current(cx).frame.decorations()),
            titlebar: Some(TitlebarOptions {
                title: Some(WINDOW_TITLE.into()),
                ..TitlebarOptions::default()
            }),
            app_id: Some(APP_ID.to_owned()),
            window_min_size: Some(size(gpui::px(480.), gpui::px(160.))),
            ..WindowOptions::default()
        };
        let window = cx.open_window(window_options, move |window, cx| {
            let metrics = Rc::new(RefCell::new(Metrics::new(Instant::now())));
            cx.new(|cx| {
                Workspace::new(
                    connector,
                    connection,
                    &options,
                    metrics,
                    window_failure,
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |cx| match window.await {
            // A click on a notification leads to the session it was about.
            Ok(window) => {
                cx.update(|cx| {
                    cx.on_system_notification_response(move |response, cx| {
                        let _ = window.update(cx, |workspace, window, cx| {
                            workspace.notification_clicked(&response.tag, window, cx);
                        });
                    });
                });
                if !is_asked {
                    return;
                }
                let (sender, asked) = async_channel::unbounded();
                match WindowSocket::open(&directory, move |request| {
                    let _ = sender.send_blocking(request);
                }) {
                    Ok(socket) => {
                        let socket = Rc::new(socket);
                        let known_by = Rc::downgrade(&socket);
                        *opened.borrow_mut() = Some(socket);
                        let _ = window.update(cx, |workspace, window, _| {
                            workspace.is_known_by(known_by, window);
                        });
                    }
                    Err(error) => {
                        log::warn!("the icon does not know of this window: {error}");
                    }
                }
                while let Ok(request) = asked.recv().await {
                    let done = window.update(cx, |workspace, window, cx| {
                        workspace.asked(request, window, cx);
                    });
                    if done.is_err() {
                        break;
                    }
                }
            }
            Err(error) => {
                eprintln!("gypaete-desktop: failed to open a window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    // The event loop has ended: the application has quit.
    drop(socket.take());
    let failure = failure.lock().ok().and_then(|mut failure| failure.take());
    match failure {
        Some(reason) => Err(anyhow!(reason)).context("failed to start the session"),
        None => Ok(()),
    }
}

/// Minimal logger: GPUI and its dependencies report problems (a graphics
/// adapter that cannot be used, a missing font) through the `log` crate, and
/// without a logger those messages are silently dropped.
mod logger {
    use log::{Level, LevelFilter, Log, Metadata, Record};

    struct Stderr;

    impl Log for Stderr {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.level() <= log::max_level()
        }

        fn log(&self, record: &Record<'_>) {
            if self.enabled(record.metadata()) {
                eprintln!(
                    "[{} {}] {}",
                    level_name(record.level()),
                    record.target(),
                    record.args()
                );
            }
        }

        fn flush(&self) {}
    }

    fn level_name(level: Level) -> &'static str {
        match level {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }

    /// Logs warnings and errors to standard error. `GYPAETE_LOG` selects
    /// another level: `off`, `error`, `warn`, `info`, `debug` or `trace`.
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
