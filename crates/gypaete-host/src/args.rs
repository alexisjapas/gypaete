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
use gypaete_term::{EmulatorConfig, GridSize, Palette, Rgb};

use crate::{Asked, Conversing, HostConfig};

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
        if !self.agent.is_empty() {
            option("--agent", self.agent.clone().into());
        }
        if !self.repository.is_empty() {
            option("--repository", self.repository.clone().into());
        }
        if !self.worktree.is_empty() {
            option("--worktree", self.worktree.clone().into());
        }
        if let Some(file) = &self.terminal_file {
            option("--terminal-file", file.clone().into());
        }
        if let Some(conversation) = &self.conversation {
            option("--conversation", conversation.first.clone().into());
            if let Some(file) = &conversation.file {
                option("--conversation-file", file.clone().into());
            }
            if conversation.from_terminal {
                option("--conversation-from", "terminal".into());
            }
        }
        option("--cols", self.size.cols.to_string().into());
        option("--rows", self.size.rows.to_string().into());
        option("--cell-width", self.cell_pixels.0.to_string().into());
        option("--cell-height", self.cell_pixels.1.to_string().into());
        option(
            "--scrollback",
            self.emulator.scrollback_lines.to_string().into(),
        );
        // Only when it is not the one a host has by itself.
        if self.emulator.palette != Palette::default() {
            option("--palette", palette_to_text(&self.emulator.palette).into());
        }
        if let Some(asked) = &self.asked {
            if let Some(program) = &asked.program {
                option("--asked-program", program.clone());
            }
            // A list of any words: their number first, then the words.
            option("--asked-args", asked.args.len().to_string().into());
            args.extend(asked.args.iter().cloned());
        }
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
        let mut agent = String::new();
        let mut repository = String::new();
        let mut worktree = String::new();
        let mut terminal_file = None;
        let mut conversation: Option<Conversing> = None;
        let mut size = GridSize::default();
        let mut cell_pixels = (0, 0);
        let mut emulator = EmulatorConfig::default();
        let mut command = Command::default();
        let mut asked_program = None;
        let mut asked_args = None;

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
                "--agent" => agent = text(option, value)?,
                "--repository" => repository = text(option, value)?,
                "--worktree" => worktree = text(option, value)?,
                "--terminal-file" => terminal_file = Some(PathBuf::from(value)),
                "--conversation" => {
                    conversation.get_or_insert_default().first = text(option, value)?;
                }
                "--conversation-file" => {
                    conversation.get_or_insert_default().file = Some(PathBuf::from(value));
                }
                "--conversation-from" => {
                    conversation.get_or_insert_default().from_terminal = true;
                }
                "--asked-program" => asked_program = Some(value),
                "--cols" => size.cols = number(option, value)?,
                "--rows" => size.rows = number(option, value)?,
                "--cell-width" => cell_pixels.0 = number(option, value)?,
                "--cell-height" => cell_pixels.1 = number(option, value)?,
                "--scrollback" => emulator.scrollback_lines = number(option, value)?,
                "--palette" => {
                    let value = text(option, value)?;
                    emulator.palette = palette_from_text(&value)
                        .ok_or_else(|| format!("{option}: {value:?} is not 19 colors"))?;
                }
                "--asked-args" => {
                    let count: usize = number(option, value)?;
                    let asked: Vec<OsString> = args.by_ref().take(count).collect();
                    if asked.len() != count {
                        return Err(format!("{option} announces {count} words"));
                    }
                    asked_args = Some(asked);
                }
                _ => return Err(format!("unknown option {option}")),
            }
        }

        Ok(HostConfig {
            socket: socket.ok_or("--socket is required")?,
            id: id.ok_or("--id is required")?,
            name,
            agent,
            command,
            // The arguments are always there when something was asked.
            asked: asked_args.map(|args| Asked {
                program: asked_program,
                args,
            }),
            repository,
            worktree,
            size,
            cell_pixels,
            emulator,
            build: String::new(),
            terminal_file,
            conversation,
        })
    }
}

/// The 16 ANSI colors, the foreground, the background and the cursor, each
/// as six hexadecimal digits, with commas between them.
fn palette_to_text(palette: &Palette) -> String {
    let colors: Vec<String> = palette
        .ansi
        .iter()
        .chain([&palette.foreground, &palette.background, &palette.cursor])
        .map(|color| format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b))
        .collect();
    colors.join(",")
}

fn palette_from_text(text: &str) -> Option<Palette> {
    let colors: Vec<Rgb> = text
        .split(',')
        .map(|color| {
            let digits = color.len() == 6;
            let value = u32::from_str_radix(color, 16).ok();
            value.filter(|_| digits).map(Rgb::from_hex)
        })
        .collect::<Option<_>>()?;
    let (ansi, [foreground, background, cursor]) = colors.split_first_chunk::<16>()? else {
        return None;
    };
    Some(Palette {
        ansi: *ansi,
        foreground: *foreground,
        background: *background,
        cursor: *cursor,
    })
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
            agent: "claude".to_owned(),
            command: Command::new("claude").args(["--settings", "/run/s.json", "--", "-x"]),
            asked: Some(Asked {
                program: Some("claude".into()),
                args: vec!["--".into(), "-x".into(), "--socket".into()],
            }),
            repository: "gypaete".to_owned(),
            worktree: "fix-scroll".to_owned(),
            size: GridSize::new(112, 34),
            cell_pixels: (9, 18),
            emulator: EmulatorConfig {
                scrollback_lines: 2_000,
                palette: Palette::marble(),
            },
            // Not an argument: a host is not told which build it is.
            build: String::new(),
            conversation: Some(Conversing {
                first: "-- repair it\nthen test".to_owned(),
                file: Some(PathBuf::from("/home/someone/7.conversation")),
                from_terminal: true,
            }),
            terminal_file: Some(PathBuf::from(
                "/home/someone/.local/share/gypaete/7.terminal",
            )),
        }
    }

    fn assert_same(left: &HostConfig, right: &HostConfig) {
        assert_eq!(left.socket, right.socket);
        assert_eq!(left.id, right.id);
        assert_eq!(left.name, right.name);
        assert_eq!(left.agent, right.agent);
        assert_eq!(left.command.program, right.command.program);
        assert_eq!(left.command.args, right.command.args);
        assert_eq!(left.asked, right.asked);
        assert_eq!(left.repository, right.repository);
        assert_eq!(left.worktree, right.worktree);
        assert_eq!(left.terminal_file, right.terminal_file);
        assert_eq!(left.conversation, right.conversation);
        assert_eq!(left.size, right.size);
        assert_eq!(left.cell_pixels, right.cell_pixels);
        assert_eq!(
            left.emulator.scrollback_lines,
            right.emulator.scrollback_lines
        );
        assert_eq!(left.emulator.palette, right.emulator.palette);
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
            agent: String::new(),
            asked: None,
            repository: String::new(),
            worktree: String::new(),
            terminal_file: None,
            conversation: None,
            emulator: EmulatorConfig::default(),
            ..config.clone()
        };
        let parsed = HostConfig::from_args(shell.to_args()).expect("parses");
        assert_same(&parsed, &shell);
        assert_eq!(parsed.command.program, None);

        // The shell of the user can be what was asked, and the main working
        // tree of a repository has no name.
        let asked_a_shell = HostConfig {
            asked: Some(Asked::default()),
            worktree: String::new(),
            // Nothing is said of a conversation but that it is one.
            conversation: Some(Conversing::default()),
            ..config
        };
        let parsed = HostConfig::from_args(asked_a_shell.to_args()).expect("parses");
        assert_same(&parsed, &asked_a_shell);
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
            parse(&["--asked-args", "2", "one"]),
            "--asked-args announces 2 words"
        );
        assert_eq!(
            parse(&["--palette", "2b1a21,red"]),
            "--palette: \"2b1a21,red\" is not 19 colors"
        );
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
