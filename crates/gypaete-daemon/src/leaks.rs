//! What should perhaps not leave this computer: passwords, keys, addresses,
//! home directories and the words of the user, looked for in what a merge or
//! a push would add.
//!
//! It informs, and prevents nothing: whoever asked says what was found, and
//! the user decides. Three things look, each of them optional:
//!
//! - Betterleaks, with its own rules and those of `leaks/rules.toml`, or with
//!   the rules file of the repository when it has one;
//! - or, in its place, the executable `.gypaete/scan` of the main working
//!   tree. As for the other scripts, it is never that of the worktree that is
//!   looked at;
//! - Gypaete itself, for the words the user wrote in a file of theirs.
//!
//! What is found is never kept nor told, only its kind and where it is. What
//! the programs write is not logged either.

use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gypaete_git::{Added, REPOSITORY_VARIABLES};
use gypaete_proto::local::REPOSITORY_VARIABLE;
use gypaete_proto::{ErrorReply, Leak, LeakSettings, Leaks, LookForLeaks, Looked};
use serde_json::{Value, json};

use crate::files;
use crate::repositories::{Known, Repositories, called, failed, usable};
use crate::together::Merge;

/// What looks in the place of Betterleaks, from the main working tree.
const SCAN_SCRIPT: &str = ".gypaete/scan";
/// The rules that a repository can have for Betterleaks, or for Gitleaks,
/// which it follows.
const RULES_FILES: [&str; 2] = [".betterleaks.toml", ".gitleaks.toml"];

/// The rules of Gypaete, on top of those of Betterleaks.
const RULES: &str = include_str!("leaks/rules.toml");
/// What it is that they are on top of.
const ON_TOP: &str = "useDefault = true";
/// What each finds, in words.
const KINDS: [(&str, &str); 4] = [
    ("gypaete-ip-address", "public IP address"),
    ("gypaete-ipv6-address", "public IP address"),
    ("gypaete-email", "e-mail address"),
    ("gypaete-home", "home directory of someone"),
];

/// Read by Betterleaks before the rules it is given here, or in their place.
const RULES_VARIABLES: [&str; 4] = [
    "BETTERLEAKS_CONFIG",
    "GITLEAKS_CONFIG",
    "BETTERLEAKS_CONFIG_TOML",
    "GITLEAKS_CONFIG_TOML",
];

/// How long is spent on it in all: a merge or a push waits no longer.
const LONGEST: Duration = Duration::from_secs(30);
/// The most that is read of what a program writes.
const MOST_BYTES: u64 = 16 << 20;
/// How many words of the user are counted, at most.
const MOST_FOUND: usize = 10_000;
/// How many are told.
const MOST_TOLD: usize = 50;
/// How long what is told of each can be, in characters.
const PATH_CHARACTERS: usize = 300;
const KIND_CHARACTERS: usize = 120;

/// The exit code Betterleaks is asked for when it finds something: 1 is also
/// that of an error.
const FOUND: i32 = 9;

/// Where the words of the user are, from their configuration directory.
const WORDS_FILE: &str = "gypaete/private-words";
const WORDS_BYTES: u64 = 64 << 10;

/// Where the choice of the user for all repositories is kept.
const CHOICE_FILE: &str = "leaks.json";

/// What looks for them on this computer.
#[derive(Clone, Debug, Default)]
pub struct LeakTools {
    /// Where Betterleaks can be, the first place first.
    pub betterleaks: Vec<PathBuf>,
    /// The file of the words of the user: one a line, but for the empty ones
    /// and those that start with `#`.
    pub words: PathBuf,
}

impl LeakTools {
    /// Those of the user: the Betterleaks that was installed with `program`,
    /// or else the one on the `PATH`, and the words of their configuration
    /// directory.
    pub fn from_env(program: &Path) -> Self {
        let program = program.canonicalize();
        let beside = program.ok().and_then(|program| {
            let root = program.parent()?.parent()?;
            Some(root.join("libexec/gypaete/betterleaks"))
        });
        let path = std::env::var_os("PATH").unwrap_or_default();
        let set = |name: &str| {
            let path = std::env::var_os(name).map(PathBuf::from);
            path.filter(|path| path.is_absolute())
        };
        let config = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")));
        Self {
            betterleaks: (beside.into_iter())
                .chain(
                    std::env::split_paths(&path)
                        .filter(|directory| directory.is_absolute())
                        .map(|directory| directory.join("betterleaks")),
                )
                .collect(),
            words: config.map_or_else(PathBuf::new, |config| config.join(WORDS_FILE)),
        }
    }

    fn found_betterleaks(&self) -> Option<&Path> {
        let mut places = self.betterleaks.iter();
        places
            .find(|place| is_executable(place))
            .map(PathBuf::as_path)
    }

    /// The words of the user, in lower case. None without the file.
    fn read_words(&self) -> Result<Vec<String>, String> {
        let mut text = Vec::new();
        let read = std::fs::File::open(&self.words)
            .and_then(|file| file.take(WORDS_BYTES).read_to_end(&mut text));
        match read {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("your own words cannot be read: {error}")),
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&text);
        let words = text.lines().map(str::trim);
        let words = words.filter(|word| !word.is_empty() && !word.starts_with('#'));
        Ok(words.map(str::to_lowercase).collect())
    }
}

fn is_executable(path: &Path) -> bool {
    let about = path.metadata();
    about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
}

/// What a program wrote, once it ended.
struct Ended {
    code: Option<i32>,
    written: Vec<u8>,
    /// It wrote more than that.
    more: bool,
    /// The last line of what went wrong.
    said: String,
}

/// Runs a program that must not last: it is ended, with what it started, when
/// it does.
fn run(mut command: Command, until: Instant) -> Result<Ended, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| format!("it cannot be run: {error}"))?;
    let (written, is_written) = mpsc::channel();
    let (said, is_said) = mpsc::channel();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let begun = read_away(stdout, written).and_then(|()| read_away(stderr, said));
    let left = || until.saturating_duration_since(Instant::now());
    let read = begun.ok().and_then(|()| {
        let written: (Vec<u8>, bool) = is_written.recv_timeout(left()).ok()?;
        let said: (Vec<u8>, bool) = is_said.recv_timeout(left()).ok()?;
        Some((written, said))
    });
    let Some(((written, more), (said, _))) = read else {
        if let Some(group) = rustix::process::Pid::from_raw(child.id().cast_signed()) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = child.wait();
        return Err(format!("it took more than {} seconds", LONGEST.as_secs()));
    };
    let status = child.wait().map_err(|error| error.to_string())?;
    let said = String::from_utf8_lossy(&said);
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    Ok(Ended {
        code: status.code(),
        written,
        more,
        said: shown(last.unwrap_or_default(), KIND_CHARACTERS),
    })
}

/// Reads what a program writes on a thread of its own, up to a limit, and
/// tells it once it is over, with whether there was more.
fn read_away(
    from: Option<impl Read + Send + 'static>,
    to: mpsc::Sender<(Vec<u8>, bool)>,
) -> io::Result<()> {
    thread::Builder::new()
        .name("gypaete-leaks".to_owned())
        .spawn(move || {
            let mut read = Vec::new();
            let mut more = false;
            if let Some(mut from) = from {
                let _ = from.by_ref().take(MOST_BYTES).read_to_end(&mut read);
                // It is not to wait for whoever reads.
                more = io::copy(&mut from, &mut io::sink()).is_ok_and(|more| more > 0);
            }
            let _ = to.send((read, more));
        })
        .map(drop)
}

/// Text from elsewhere on one line, no longer than that.
fn shown(text: &str, most: usize) -> String {
    let text = text.trim().chars().filter(|ch| !ch.is_control());
    let mut shown: String = text.take(most + 1).collect();
    if shown.chars().count() > most {
        shown = shown.chars().take(most - 1).collect();
        shown.push('…');
    }
    shown
}

/// Which rules Betterleaks follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rules {
    /// Its own and those of Gypaete.
    Ours,
    /// Those of the repository, in this file, as they are.
    Theirs(&'static str),
    /// Those of Gypaete alone, less what that file passes over everywhere.
    OursBeside(&'static str),
}

/// Betterleaks, in the main working tree at `root`, for what `commits` stand
/// for. What it finds is taken out of what it writes, and it asks nobody
/// whether a key works: it stays on this computer.
fn betterleaks(program: &Path, root: &Path, commits: &[String], rules: Rules) -> Command {
    let mut command = Command::new(program);
    for variable in REPOSITORY_VARIABLES.iter().chain(&RULES_VARIABLES) {
        command.env_remove(variable);
    }
    command
        .current_dir(root)
        .args(["git", "--no-banner", "--no-color", "--log-level=error"])
        .args(["--validation=false", "--redact=100"])
        .arg(format!("--exit-code={FOUND}"))
        // Before it is ended: it then takes away what it wrote on the disk.
        .arg(format!("--timeout={}", LONGEST.as_secs().saturating_sub(5)))
        .args(["--report-format=json", "--report-path=-"])
        // What a merge adds is what its sides do not make by themselves. The
        // commits are given by their names in hexadecimal: nothing in them
        // is read otherwise.
        .arg(format!(
            "--log-opts=--diff-merges=remerge {}",
            commits.join(" ")
        ));
    match rules {
        Rules::Ours => {
            command.env("BETTERLEAKS_CONFIG_TOML", RULES);
        }
        Rules::Theirs(file) => {
            command.arg(format!("--config={file}"));
        }
        Rules::OursBeside(file) => {
            let on_top = RULES.replacen(ON_TOP, &format!("path = \"{file}\""), 1);
            let ours: Vec<&str> = KINDS.iter().map(|(rule, _)| *rule).collect();
            command
                .env("BETTERLEAKS_CONFIG_TOML", on_top)
                .arg(format!("--enable-rule={}", ours.join(",")));
        }
    }
    command.arg(".");
    command
}

/// What Betterleaks calls a rule, in words.
fn kind_of(rule: &str) -> String {
    if let Some((_, kind)) = KINDS.iter().find(|(known, _)| *known == rule) {
        return (*kind).to_owned();
    }
    if rule == "generic-api-key" {
        return "password or key".to_owned();
    }
    // Some come in several, with a number.
    let rule = rule.trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.');
    let words = rule.replace(['-', '_'], " ");
    if words.is_empty() {
        "secret".to_owned()
    } else {
        shown(&words, KIND_CHARACTERS)
    }
}

/// Reads the report of Betterleaks. What was found is not read from it, even
/// if it was taken out already.
fn read_report(report: &[u8]) -> Option<Vec<Leak>> {
    let report: Value = serde_json::from_slice(report).ok()?;
    if report.is_null() {
        return Some(Vec::new());
    }
    let read = |leak: &Value| {
        let text = |key: &str| leak.get(key).and_then(Value::as_str).unwrap_or_default();
        let line = leak.get("StartLine").and_then(Value::as_u64);
        Leak {
            path: shown(text("File"), PATH_CHARACTERS),
            line: line.and_then(|line| line.try_into().ok()).unwrap_or(0),
            kind: kind_of(text("RuleID")),
            commit: shown(text("Commit"), 64),
        }
    };
    Some(report.as_array()?.iter().map(read).collect())
}

/// Reads a line of `.gypaete/scan`: `path:line: kind`, or anything else, which
/// is then told as it is.
fn read_line(line: &str) -> Leak {
    let placed = line.split_once(": ").and_then(|(place, kind)| {
        let (path, line) = place.rsplit_once(':')?;
        let line = line.parse().ok()?;
        (!path.is_empty()).then_some((path, line, kind))
    });
    let (path, line, kind) = placed.unwrap_or(("", 0, line));
    Leak {
        path: shown(path, PATH_CHARACTERS),
        line,
        kind: shown(kind, KIND_CHARACTERS),
        commit: String::new(),
    }
}

/// What is known so far of what is looked at.
#[derive(Default)]
struct Finding {
    found: Vec<Leak>,
    trouble: Vec<String>,
}

impl Finding {
    fn with_betterleaks(
        &mut self,
        program: &Path,
        root: &Path,
        commits: &[String],
        until: Instant,
    ) {
        let theirs = RULES_FILES
            .into_iter()
            .find(|file| root.join(file).is_file());
        let rules = match theirs {
            None => vec![Rules::Ours],
            Some(file) => vec![Rules::Theirs(file), Rules::OursBeside(file)],
        };
        for rules in rules {
            let ended = match run(betterleaks(program, root, commits, rules), until) {
                Ok(ended) => ended,
                Err(why) => return self.failed("Betterleaks", &why),
            };
            if ended.more {
                self.found.push(countless());
                continue;
            }
            match read_report(&ended.written) {
                Some(found) => self.found.extend(found),
                None if ended.code == Some(0) => {}
                None => return self.failed("Betterleaks", &ended.said),
            }
            // What it could read is told all the same.
            if !matches!(ended.code, Some(0 | FOUND)) {
                return self.failed("Betterleaks", &ended.said);
            }
        }
    }

    fn with_script(&mut self, script: &Path, root: &Path, commits: &[String], until: Instant) {
        let mut command = Command::new(script);
        for variable in REPOSITORY_VARIABLES {
            command.env_remove(variable);
        }
        command
            .args(commits)
            .current_dir(root)
            .env(REPOSITORY_VARIABLE, root);
        let ended = match run(command, until) {
            Ok(ended) => ended,
            Err(why) => return self.failed(SCAN_SCRIPT, &why),
        };
        match ended.code {
            Some(0) => {}
            Some(1) => {
                let written = String::from_utf8_lossy(&ended.written);
                let lines = written.lines().filter(|line| !line.trim().is_empty());
                let before = self.found.len();
                self.found.extend(lines.map(read_line));
                if ended.more || self.found.len() == before {
                    self.found.push(countless());
                }
            }
            // What it says of it can hold what it found.
            Some(code) => self.failed(SCAN_SCRIPT, &format!("it ended with exit code {code}")),
            None => self.failed(SCAN_SCRIPT, "it was interrupted"),
        }
    }

    fn failed(&mut self, what: &str, why: &str) {
        let why = if why.is_empty() {
            "it does not say why"
        } else {
            why
        };
        self.trouble.push(format!("{what} could not look: {why}"));
    }

    /// Each place once, the first ones in the order of their paths, and how
    /// many more there are.
    fn told(mut self, looked: Looked) -> Leaks {
        self.found.sort();
        self.found.dedup_by(|one, other| {
            let place = |leak: &Leak| (leak.path.clone(), leak.line, leak.kind.clone());
            // Without a place, the commit is all that tells them apart.
            place(one) == place(other) && (!one.path.is_empty() || one.commit == other.commit)
        });
        let more = self.found.len().saturating_sub(MOST_TOLD);
        self.found.truncate(MOST_TOLD);
        Leaks {
            looked,
            found: self.found,
            more: more.try_into().unwrap_or(u32::MAX),
            trouble: self.trouble.join("; "),
            head: String::new(),
        }
    }
}

/// Something was found, and it is not told what.
fn countless() -> Leak {
    Leak {
        kind: "more than can be listed".to_owned(),
        ..Leak::default()
    }
}

/// Whether this is the name of a commit, in full or in part.
fn is_commit(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Where a word of the user is, if this has one.
fn word_in(words: &[String], commit: &str, added: Added<'_>) -> Option<Leak> {
    let (text, path, line, kind) = match added {
        Added::Message(text) => (text, "", 0, "word of yours, in a commit message"),
        Added::Path(path) => (path, "", 0, "word of yours, in the name of a file"),
        Added::Line { path, number, text } => (text, path, number, "word of yours"),
    };
    let text = text.to_lowercase();
    words.iter().any(|word| text.contains(word)).then(|| Leak {
        path: shown(path, PATH_CHARACTERS),
        line,
        kind: kind.to_owned(),
        commit: commit.to_owned(),
    })
}

impl Repositories {
    /// What a merge or a push of a worktree would add that should perhaps not
    /// leave this computer.
    pub(crate) fn look_for_leaks(&self, asked: &LookForLeaks) -> Result<Leaks, ErrorReply> {
        let known = self.resolve(&asked.repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let worktree = called(&listed, &known.name, &asked.name)?;
        let head = worktree.head.clone();
        if head.is_empty() {
            return Err(failed("nothing is committed there"));
        }
        let commits = if !self.looks_for_leaks(&known) {
            Vec::new()
        } else if asked.push {
            let (_, _, there) = self.goes_to(&asked.repository, &asked.name)?;
            match self.git.not_on(&known.path, &head, &there.remote) {
                Ok(commits) => commits,
                // It can still be pushed: the user is asked.
                Err(error) => {
                    return Ok(Leaks {
                        trouble: format!("what it would add is not known: {error}"),
                        head,
                        ..Leaks::default()
                    });
                }
            }
        } else {
            vec![head.clone(), format!("^{}", main.head)]
        };
        let leaks = self.leaks_of(&known, &commits);
        Ok(Leaks { head, ..leaks })
    }

    /// The same for worktrees that are merged at once: what was tested, less
    /// what the user was told of.
    pub(crate) fn leaks_of_merge(&self, merge: &Merge) -> Leaks {
        let Ok(known) = self.resolve(&merge.repository, None) else {
            return Leaks::default();
        };
        // A client gave some of them, and git takes other things than names.
        let seen = merge.carry.seen.iter().filter(|commit| is_commit(commit));
        let seen = [&merge.base].into_iter().chain(seen);
        let commits: Vec<String> = [merge.tested.clone()]
            .into_iter()
            .chain(seen.map(|commit| format!("^{commit}")))
            .collect();
        self.leaks_of(&known, &commits)
    }

    /// What the commits add that `commits` stand for, as `git log` takes
    /// them.
    fn leaks_of(&self, known: &Known, commits: &[String]) -> Leaks {
        if !self.looks_for_leaks(known) {
            return Leaks {
                looked: Looked::Off,
                ..Leaks::default()
            };
        }
        let root = &known.path;
        let script = root.join(SCAN_SCRIPT);
        let program = self.leak_tools.found_betterleaks();
        let looked = if is_executable(&script) {
            Looked::WithScript
        } else if program.is_some() {
            Looked::WithBetterleaks
        } else {
            Looked::WithoutScanner
        };
        let mut finding = Finding::default();
        if commits.is_empty() {
            return finding.told(looked);
        }
        let until = Instant::now() + LONGEST;
        match (looked, program) {
            (Looked::WithScript, _) => finding.with_script(&script, root, commits, until),
            (_, Some(program)) => finding.with_betterleaks(program, root, commits, until),
            _ => {}
        }
        match self.leak_tools.read_words() {
            Ok(words) if words.is_empty() => {}
            Ok(words) => {
                let left = until.saturating_duration_since(Instant::now());
                let read = self.git.added(root, commits, left, &mut |commit, added| {
                    if finding.found.len() < MOST_FOUND {
                        finding.found.extend(word_in(&words, commit, added));
                    }
                });
                if let Err(error) = read {
                    let why = format!("your own words were not looked for everywhere: {error}");
                    finding.trouble.push(why);
                }
            }
            Err(why) => finding.trouble.push(why),
        }
        finding.told(looked)
    }

    fn looks_for_leaks(&self, known: &Known) -> bool {
        known.leaks && self.leaks_on()
    }

    /// Whether they are looked for on this computer. They are unless the user
    /// turned it off.
    fn leaks_on(&self) -> bool {
        let text = files::read(&self.data_dir().join(CHOICE_FILE));
        let kept: Option<Value> = text
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok());
        kept.and_then(|kept| kept.get("on")?.as_bool()) != Some(false)
    }

    /// Has them looked for in a repository, or in all of them without a name;
    /// or not.
    pub(crate) fn set_leaks(&self, repository: &str, on: bool) -> Result<(), ErrorReply> {
        if repository.is_empty() {
            let text = format!("{:#}\n", json!({ "version": 1, "on": on }));
            return files::replace(self.data_dir(), CHOICE_FILE, &text);
        }
        self.set_leaks_of(repository, on)
    }

    pub(crate) fn leak_settings(&self) -> LeakSettings {
        let path = |path: &Path| path.to_string_lossy().into_owned();
        let tools = &self.leak_tools;
        let words = tools.read_words().map_or(0, |words| words.len());
        LeakSettings {
            on: self.leaks_on(),
            betterleaks: tools.found_betterleaks().map(path).unwrap_or_default(),
            words_file: path(&tools.words),
            words: words.try_into().unwrap_or(u32::MAX),
        }
    }
}

#[cfg(test)]
mod tests;
