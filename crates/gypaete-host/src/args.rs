//! A [`HostConfig`] as command-line arguments.
//!
//! The daemon starts each host as a process of its own, and this is how it
//! tells it what to do. Both directions live here so that they cannot drift
//! apart. The working directory and the environment are not arguments: the
//! daemon gives the host process the ones the program must have.

use std::ffi::OsString;
use std::path::PathBuf;

use gypaete_proto::SessionId;
use gypaete_term::pty::Command;
use gypaete_term::{EmulatorConfig, GridSize};

use crate::HostConfig;

impl HostConfig {
    /// The arguments that make a host run this session, to be parsed by
    /// [`HostConfig::from_args`].
    pub fn to_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        let mut option = |name: &str, value: OsString| {
            args.push(name.into());
            args.push(value);
        };
        option("--socket", self.socket.clone().into());
        option("--id", self.id.as_str().into());
        option("--name", self.name.clone().into());
        option("--cols", self.size.cols.to_string().into());
        option("--rows", self.size.rows.to_string().into());
        option("--cell-width", self.cell_pixels.0.to_string().into());
        option("--cell-height", self.cell_pixels.1.to_string().into());
        option(
            "--scrollback",
            self.emulator.scrollback_lines.to_string().into(),
        );
        // Everything after `--` is the program, whatever it looks like.
        if let Some(program) = &self.command.program {
            args.push("--".into());
            args.push(program.clone());
            args.extend(self.command.args.iter().cloned());
        }
        args
    }

    /// Parses what [`HostConfig::to_args`] produced. The error is a sentence
    /// for whoever started the host by hand.
    pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut socket = None;
        let mut id = None;
        let mut name = String::new();
        let mut size = GridSize::default();
        let mut cell_pixels = (0, 0);
        let mut emulator = EmulatorConfig::default();
        let mut command = Command::default();

        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let Some(option) = arg.to_str() else {
                return Err(format!("unexpected argument {arg:?}"));
            };
            if option == "--" {
                command.program = args.next();
                command.args = args.collect();
                break;
            }
            let value = args
                .next()
                .ok_or_else(|| format!("{option} needs a value"))?;
            match option {
                "--socket" => socket = Some(PathBuf::from(value)),
                "--id" => id = Some(SessionId::new(text(option, value)?)),
                "--name" => name = text(option, value)?,
                "--cols" => size.cols = number(option, value)?,
                "--rows" => size.rows = number(option, value)?,
                "--cell-width" => cell_pixels.0 = number(option, value)?,
                "--cell-height" => cell_pixels.1 = number(option, value)?,
                "--scrollback" => emulator.scrollback_lines = number(option, value)?,
                _ => return Err(format!("unknown option {option}")),
            }
        }

        Ok(HostConfig {
            socket: socket.ok_or("--socket is required")?,
            id: id.ok_or("--id is required")?,
            name,
            command,
            size,
            cell_pixels,
            emulator,
        })
    }
}

fn text(option: &str, value: OsString) -> Result<String, String> {
    value
        .into_string()
        .map_err(|value| format!("{option}: {value:?} is not valid text"))
}

fn number<T: std::str::FromStr>(option: &str, value: OsString) -> Result<T, String> {
    let value = text(option, value)?;
    value
        .parse()
        .map_err(|_| format!("{option}: {value:?} is not a number in range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> HostConfig {
        HostConfig {
            socket: PathBuf::from("/run/user/1000/gypaete/hosts/7.sock"),
            id: SessionId::new("7"),
            name: "review the parser".to_owned(),
            command: Command::new("claude").args(["--continue", "--", "-x"]),
            size: GridSize::new(112, 34),
            cell_pixels: (9, 18),
            emulator: EmulatorConfig {
                scrollback_lines: 2_000,
                ..EmulatorConfig::default()
            },
        }
    }

    fn assert_same(left: &HostConfig, right: &HostConfig) {
        assert_eq!(left.socket, right.socket);
        assert_eq!(left.id, right.id);
        assert_eq!(left.name, right.name);
        assert_eq!(left.command.program, right.command.program);
        assert_eq!(left.command.args, right.command.args);
        assert_eq!(left.size, right.size);
        assert_eq!(left.cell_pixels, right.cell_pixels);
        assert_eq!(
            left.emulator.scrollback_lines,
            right.emulator.scrollback_lines
        );
    }

    #[test]
    fn arguments_round_trip() {
        let config = config();
        let parsed = HostConfig::from_args(config.to_args()).expect("parses");
        assert_same(&parsed, &config);

        // Without a program, the host runs the user's shell.
        let shell = HostConfig {
            command: Command::default(),
            name: String::new(),
            ..config
        };
        let parsed = HostConfig::from_args(shell.to_args()).expect("parses");
        assert_same(&parsed, &shell);
        assert_eq!(parsed.command.program, None);
    }

    #[test]
    fn mistakes_are_explained() {
        let parse = |args: &[&str]| {
            HostConfig::from_args(args.iter().map(OsString::from)).expect_err("refused")
        };
        assert_eq!(parse(&[]), "--socket is required");
        assert_eq!(parse(&["--socket", "/s"]), "--id is required");
        assert_eq!(parse(&["--socket"]), "--socket needs a value");
        assert_eq!(parse(&["--colour", "1"]), "unknown option --colour");
        assert_eq!(
            parse(&["--cols", "many"]),
            "--cols: \"many\" is not a number in range"
        );
        assert_eq!(
            parse(&["--rows", "70000"]),
            "--rows: \"70000\" is not a number in range"
        );
    }
}
