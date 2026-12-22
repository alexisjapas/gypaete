//! Command-line options of the desktop application.

use std::ffi::OsString;

use gypaete_term::pty::Command;

pub(crate) const USAGE: &str = "\
Usage: gypaete-desktop [OPTIONS] [--] [COMMAND [ARGS]...]

Opens a terminal window running COMMAND, or your shell if none is given.

Options:
      --metrics           Print frame and memory statistics on exit
      --bench-typing[=N]  Type N characters (default 300) into `cat`, print
                          the measured input latency, then exit
  -h, --help              Print this help
  -V, --version           Print the version";

/// Number of characters typed by `--bench-typing` when no count is given.
const DEFAULT_BENCH_KEYSTROKES: u32 = 300;

#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    pub(crate) command: Command,
    /// Print statistics when the application exits.
    pub(crate) metrics: bool,
    /// Type this many characters automatically, then exit.
    pub(crate) bench_typing: Option<u32>,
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
    for arg in args.by_ref() {
        let Some(text) = arg.to_str() else {
            command.push(arg);
            break;
        };
        match text {
            "--" => break,
            "-h" | "--help" => return Ok(Invocation::Help),
            "-V" | "--version" => return Ok(Invocation::Version),
            "--metrics" => options.metrics = true,
            "--bench-typing" => options.bench_typing = Some(DEFAULT_BENCH_KEYSTROKES),
            _ => {
                if let Some(count) = text.strip_prefix("--bench-typing=") {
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

    if options.bench_typing.is_some() {
        if !command.is_empty() {
            return Err("--bench-typing runs its own program and takes no COMMAND".to_owned());
        }
        // `cat` leaves the terminal driver's echo on: each typed character
        // comes straight back, which isolates our own latency from a shell's.
        options.command = Command::new("cat");
        options.metrics = true;
    } else if let Some((program, args)) = command.split_first() {
        options.command = Command::new(program).args(args.iter().cloned());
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
        assert_eq!(options.command.program, None);
        assert!(!options.metrics);
        assert_eq!(options.bench_typing, None);
    }

    #[test]
    fn command_keeps_its_own_flags() {
        let options = run(&["--metrics", "claude", "--resume", "-h"]);
        assert!(options.metrics);
        assert_eq!(options.command.program, Some(OsString::from("claude")));
        assert_eq!(options.command.args, ["--resume", "-h"].map(OsString::from));
    }

    #[test]
    fn double_dash_ends_the_options() {
        let options = run(&["--", "--metrics"]);
        assert!(!options.metrics);
        assert_eq!(options.command.program, Some(OsString::from("--metrics")));
    }

    #[test]
    fn bench_typing_runs_cat_and_reports() {
        let options = run(&["--bench-typing=50"]);
        assert_eq!(options.bench_typing, Some(50));
        assert!(options.metrics);
        assert_eq!(options.command.program, Some(OsString::from("cat")));

        assert_eq!(
            run(&["--bench-typing"]).bench_typing,
            Some(DEFAULT_BENCH_KEYSTROKES)
        );
    }

    #[test]
    fn rejects_bad_input() {
        let parse = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert!(parse(&["--nope"]).is_err());
        assert!(parse(&["--bench-typing=0"]).is_err());
        assert!(parse(&["--bench-typing=many"]).is_err());
        assert!(parse(&["--bench-typing", "sh"]).is_err());
        assert!(matches!(parse(&["--help"]), Ok(Invocation::Help)));
        assert!(matches!(parse(&["-V"]), Ok(Invocation::Version)));
    }
}
