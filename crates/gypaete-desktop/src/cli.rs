//! Command-line options of the desktop application.

use std::ffi::OsString;

pub(crate) const USAGE: &str = "\
Usage: gypaete-desktop [OPTIONS] [--] [COMMAND [ARGS]...]

Opens the Gypaete window on your sessions. Sessions belong to the daemon,
which is started if none is running: they go on when the window is closed.

With COMMAND, starts it in a new session. Without one, shows the sessions
that exist, or starts your shell in a first one.

The window also starts the icon of the notification area, unless one is
there already.

Options:
      --session <ID>      Show this session first, instead of the most
                          recent one
      --no-tray           Do not start the icon of the notification area.
                          Without one, nothing notifies you while no window
                          is open
      --metrics           Print frame and memory statistics on exit
      --bench-typing[=N]  Type N characters (default 300) into `cat` in a
                          session of its own, print the measured input
                          latency, then exit
  -h, --help              Print this help
  -V, --version           Print the version

Keys:
  Ctrl+Shift+T            Start your shell in a new session
  Ctrl+Shift+N            Ask for a branch and start a task in its worktree
  Ctrl+Shift+W            Close the session shown; asks first if its program
                          still runs
  Ctrl+Tab                Show the next session; with Shift, the previous one";

/// Number of characters typed by `--bench-typing` when no count is given.
const DEFAULT_BENCH_KEYSTROKES: u32 = 300;

#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    /// The program to start in a new session, with its arguments; empty
    /// for none.
    pub(crate) program: Vec<String>,
    /// Print statistics when the application exits.
    pub(crate) metrics: bool,
    /// Type this many characters automatically, then exit.
    pub(crate) bench_typing: Option<u32>,
    /// The session to show first, if it exists.
    pub(crate) session: Option<String>,
    /// Leave the icon of the notification area alone: start none.
    pub(crate) no_tray: bool,
}

#[derive(Debug)]
pub(crate) enum Invocation {
    Run(Options),
    Help,
    Version,
}

pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();

    // Options stop at the first argument that is not one: everything from
    // there on belongs to the command, flags included.
    let mut command: Vec<OsString> = Vec::new();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            command.push(arg);
            break;
        };
        match text {
            "--" => break,
            "--no-tray" => options.no_tray = true,
            "--session" => {
                let session = args.next().and_then(|session| session.into_string().ok());
                options.session =
                    Some(session.ok_or_else(|| "--session needs a session".to_owned())?);
            }
            "-h" | "--help" => return Ok(Invocation::Help),
            "-V" | "--version" => return Ok(Invocation::Version),
            "--metrics" => options.metrics = true,
            "--bench-typing" => options.bench_typing = Some(DEFAULT_BENCH_KEYSTROKES),
            _ => {
                if let Some(session) = text.strip_prefix("--session=") {
                    options.session = Some(session.to_owned());
                } else if let Some(count) = text.strip_prefix("--bench-typing=") {
                    let count = count
                        .parse::<u32>()
                        .ok()
                        .filter(|count| *count > 0)
                        .ok_or_else(|| format!("invalid keystroke count: {count:?}"))?;
                    options.bench_typing = Some(count);
                } else if text.starts_with('-') {
                    return Err(format!("unknown option: {text}"));
                } else {
                    command.push(arg);
                    break;
                }
            }
        }
    }
    command.extend(args);

    if options.session.is_some() && (!command.is_empty() || options.bench_typing.is_some()) {
        return Err("--session shows a session that exists and takes no COMMAND".to_owned());
    }
    if options.bench_typing.is_some() {
        if !command.is_empty() {
            return Err("--bench-typing runs its own program and takes no COMMAND".to_owned());
        }
        // `cat` leaves the terminal driver's echo on: each typed character
        // comes straight back, which isolates our own latency from a shell's.
        options.program = vec!["cat".to_owned()];
        options.metrics = true;
    } else {
        // A session is described to the daemon in text.
        for word in command {
            match word.into_string() {
                Ok(word) => options.program.push(word),
                Err(word) => return Err(format!("{} is not valid Unicode", word.display())),
            }
        }
    }
    Ok(Invocation::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Options {
        match parse(args.iter().map(OsString::from)) {
            Ok(Invocation::Run(options)) => options,
            other => panic!("expected a run, got {other:?}"),
        }
    }

    #[test]
    fn no_argument_runs_the_shell() {
        let options = run(&[]);
        assert!(options.program.is_empty());
        assert!(!options.metrics);
        assert_eq!(options.bench_typing, None);
    }

    #[test]
    fn command_keeps_its_own_flags() {
        let options = run(&["--metrics", "claude", "--resume", "-h"]);
        assert!(options.metrics);
        assert_eq!(options.program, ["claude", "--resume", "-h"]);
    }

    #[test]
    fn double_dash_ends_the_options() {
        let options = run(&["--", "--metrics"]);
        assert!(!options.metrics);
        assert_eq!(options.program, ["--metrics"]);
    }

    #[test]
    fn bench_typing_runs_cat_and_reports() {
        let options = run(&["--bench-typing=50"]);
        assert_eq!(options.bench_typing, Some(50));
        assert!(options.metrics);
        assert_eq!(options.program, ["cat"]);

        assert_eq!(
            run(&["--bench-typing"]).bench_typing,
            Some(DEFAULT_BENCH_KEYSTROKES)
        );
    }

    #[test]
    fn a_session_to_show_and_no_icon_can_be_asked_for() {
        let options = run(&[]);
        assert_eq!(options.session, None);
        assert!(!options.no_tray);

        let options = run(&["--session", "7", "--no-tray"]);
        assert_eq!(options.session.as_deref(), Some("7"));
        assert!(options.no_tray);
        assert!(options.program.is_empty());
        assert_eq!(run(&["--session=12"]).session.as_deref(), Some("12"));

        // After the command, they are its own.
        let options = run(&["sh", "--session", "7", "--no-tray"]);
        assert_eq!(options.session, None);
        assert!(!options.no_tray);
        assert_eq!(options.program, ["sh", "--session", "7", "--no-tray"]);
    }

    #[test]
    fn rejects_bad_input() {
        let parse = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert!(parse(&["--session"]).is_err());
        assert!(parse(&["--session", "7", "sh"]).is_err());
        assert!(parse(&["--session=7", "--bench-typing"]).is_err());
        assert!(parse(&["--nope"]).is_err());
        assert!(parse(&["--bench-typing=0"]).is_err());
        assert!(parse(&["--bench-typing=many"]).is_err());
        assert!(parse(&["--bench-typing", "sh"]).is_err());
        assert!(matches!(parse(&["--help"]), Ok(Invocation::Help)));
        assert!(matches!(parse(&["-V"]), Ok(Invocation::Version)));
    }
}
