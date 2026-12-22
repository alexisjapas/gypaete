//! Gypaete desktop application.
//!
//! Milestone 0 prototype: one window, one terminal, running a command (see
//! `docs/roadmap.md`). The terminal runs in this process for now; from
//! milestone 1 it lives in the daemon and this application only draws it.

mod cli;
mod metrics;
mod terminal_element;
mod terminal_view;
#[cfg(test)]
mod window_tests;

use std::process::ExitCode;

use anyhow::Context as _;
use gpui::{App, AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

use crate::cli::{Invocation, Options};
use crate::terminal_view::{StartFailure, TerminalView, WINDOW_TITLE};

/// Application identifier: the Wayland app id and the X11 window class.
const APP_ID: &str = "gypaete";

fn main() -> ExitCode {
    let options = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Invocation::Run(options)) => options,
        Ok(Invocation::Help) => {
            println!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Invocation::Version) => {
            println!("gypaete-desktop {}", env!("CARGO_PKG_VERSION"));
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

fn run(options: Options) -> anyhow::Result<()> {
    // The program is started by the view once the window has a size. If that
    // fails, the view quits the application and leaves the reason here.
    let start_failure = StartFailure::default();
    let view_start_failure = start_failure.clone();

    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(960.), px(600.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some(WINDOW_TITLE.into()),
                ..TitlebarOptions::default()
            }),
            app_id: Some(APP_ID.to_owned()),
            window_min_size: Some(size(px(240.), px(120.))),
            ..WindowOptions::default()
        };
        let window = cx.open_window(window_options, move |window, cx| {
            cx.new(|cx| TerminalView::new(&options, view_start_failure, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = window.await {
                eprintln!("gypaete-desktop: failed to open a window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    // The event loop has ended: the application has quit.
    let failure = start_failure
        .lock()
        .ok()
        .and_then(|mut failure| failure.take());
    match failure {
        Some(error) => Err(error).context("failed to start the terminal"),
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
