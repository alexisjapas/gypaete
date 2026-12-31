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
//!
//! What was not looked at is told too, so that nothing found is never taken
//! for more than it is: who looked, by whose rules, the files that were not
//! read, and what went wrong.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_git::{Added, GitError, REPOSITORY_VARIABLES};
use gypaete_proto::local::REPOSITORY_VARIABLE;
use gypaete_proto::{ErrorReply, Leak, LeakSettings, Leaks, LookForLeaks, Looked};
use regex::RegexSet;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use serde_json::{Value, json};

use crate::files;
use crate::repositories::{Known, Repositories, called, failed, usable};
use crate::together::Merge;

/// What looks in the place of Betterleaks, from the main working tree.
pub(crate) const SCAN_SCRIPT: &str = ".gypaete/scan";
/// The rules that a repository can have for Betterleaks, or for Gitleaks,
/// which it follows.
const RULES_FILES: [&str; 2] = [".betterleaks.toml", ".gitleaks.toml"];
/// What it can have besides, that names findings to pass over: the first that
/// is there is read.
const IGNORE_FILES: [&str; 2] = [".betterleaksignore", ".gitleaksignore"];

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

/// How long is spent on what a merge or a push adds, in all: they wait no
/// longer.
const LONGEST: Duration = Duration::from_secs(30);
/// How long what a program wrote can still take to come, once it ended.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// The most that is read of what a program writes.
const MOST_BYTES: u64 = 16 << 20;
/// How many words of the user are counted, at most.
const MOST_FOUND: usize = 10_000;
/// How many are told.
const MOST_TOLD: usize = 50;
/// How many files that were not read are told.
const MOST_UNREAD: usize = 20;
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

/// For how long something is looked at, in all.
#[derive(Clone, Copy)]
struct Limit {
    longest: Duration,
    end: Instant,
}

impl Limit {
    fn of(longest: Duration) -> Self {
        let end = Instant::now() + longest;
        Self { longest, end }
    }

    fn left(self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }
}

/// Runs a program that must not last: it is ended when it does. What it
/// started ends with it in any case.
fn run(mut command: Command, limit: Limit) -> Result<Ended, String> {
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
    let group = Pid::from_raw(child.id().cast_signed());
    // It is its end that is waited for, and not that of what it writes: a
    // program can close that and go on.
    let ended = read_away(stdout, written)
        .and_then(|()| read_away(stderr, said))
        .and_then(|()| end_of(group));
    let in_time = ended.is_ok_and(|ended| ended.recv_timeout(limit.left()).is_ok());
    // Until it was waited for, its number is its own, and that of its group.
    if let Some(group) = group {
        let _ = kill_process_group(group, Signal::KILL);
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    let read = in_time.then(|| {
        let left = || limit.left().max(LAST_WORDS);
        let written: (Vec<u8>, bool) = is_written.recv_timeout(left()).ok()?;
        let said: (Vec<u8>, bool) = is_said.recv_timeout(left()).ok()?;
        Some((written, said))
    });
    let Some(((written, more), (said, _))) = read.flatten() else {
        return Err(format!(
            "it took more than {} seconds",
            limit.longest.as_secs()
        ));
    };
    let said = String::from_utf8_lossy(&said);
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    Ok(Ended {
        code: status.code(),
        written,
        more,
        said: shown(last.unwrap_or_default(), KIND_CHARACTERS),
    })
}

/// Tells when a program ended, which is still to be waited for.
fn end_of(program: Option<Pid>) -> io::Result<mpsc::Receiver<()>> {
    let (over, is_over) = mpsc::channel();
    thread::Builder::new()
        .name("gypaete-leaks-end".to_owned())
        .spawn(move || {
            if let Some(program) = program {
                let how = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
                let _ = rustix::io::retry_on_intr(|| waitid(WaitId::Pid(program), how));
            }
            let _ = over.send(());
        })?;
    Ok(is_over)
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

/// A directory for what a program puts aside, which goes away with it: one
/// that is ended takes nothing away itself.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("gypaete-leaks-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // For the user alone, and never one that somebody else made.
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether a character is not seen, and can change how the others are: those
/// that say which way to read, above all.
fn is_unseen(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Text without what sets its colors in a terminal: `ESC [ 1;31 m`.
fn without_colors(text: &str) -> String {
    let mut pieces = text.split("\u{1b}[");
    let mut plain = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let is_of_it = |ch: char| ch.is_ascii_digit() || matches!(ch, ';' | ':' | '?');
        let rest = piece.trim_start_matches(is_of_it);
        // The letter that ends it.
        let rest = rest.strip_prefix(|ch: char| ch.is_ascii_alphabetic());
        plain.push_str(rest.unwrap_or(piece));
    }
    plain
}

/// Text from elsewhere on one line, no longer than that.
fn shown(text: &str, most: usize) -> String {
    let text = without_colors(text);
    let text = text.trim().chars().filter(|ch| !is_unseen(*ch));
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
fn betterleaks(
    program: &Path,
    root: &Path,
    commits: &[String],
    rules: Rules,
    limit: Limit,
) -> Command {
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
        .arg(format!(
            "--timeout={}",
            limit.longest.as_secs().saturating_sub(5)
        ))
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

/// The files that Betterleaks passes over for their names, as patterns.
const PASSED_OVER: &str = include_str!("leaks/passed-over.toml");
/// Those of documents and programs, which it cannot read: they are not
/// committed as a matter of course, as the others are.
const DOCUMENTS: &str = r"(?i)\.(?:docx?|xlsx?|pdf|bin|socket|vsidx|v2|suo|wsuo|dll|pdb|exe|gltf)$";
/// Pictures that it does not name: it does not read them either.
const PICTURES: &str = r"(?i)\.(?:avif|heic|icns|ico|jxl|webp)$";

/// What the name of a file says of whether it is read.
struct Names {
    passed_over: RegexSet,
    ordinary: RegexSet,
}

static NAMES: LazyLock<Names> = LazyLock::new(|| {
    let set = |patterns: Vec<&str>| {
        // They come with this program, and a test reads them.
        RegexSet::new(patterns).unwrap_or_else(|_| RegexSet::empty())
    };
    let ordinary = passed_over().filter(|pattern| *pattern != DOCUMENTS);
    Names {
        passed_over: set(passed_over().collect()),
        ordinary: set(ordinary.chain([PICTURES]).collect()),
    }
});

fn passed_over() -> impl Iterator<Item = &'static str> {
    PASSED_OVER.lines().filter_map(|line| {
        let pattern = line.trim().strip_prefix("'''")?;
        pattern.strip_suffix("''',")
    })
}

/// Whether Betterleaks passes over a file for its name alone, with its own
/// rules. They are those of its version 1.10.1; a test asks it.
fn is_passed_over(path: &str) -> bool {
    NAMES.passed_over.is_match(path)
}

/// Whether nobody expects a file to be read, for its name: a picture, a font,
/// a lock file, or what was installed.
fn is_ordinary(path: &str) -> bool {
    NAMES.ordinary.is_match(path)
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
    /// The files of the repository that say what is passed over.
    rules: Vec<String>,
    /// Those that were not read, after whether that is ordinary: the others
    /// come first.
    unread: BTreeSet<(bool, String)>,
    /// How many things only the rules of the repository have passed over.
    left_out: usize,
    /// The files that pass over nothing by their name alone.
    reads_all_names: bool,
}

impl Finding {
    fn with_betterleaks(&mut self, program: &Path, root: &Path, commits: &[String], limit: Limit) {
        let first = |files: [&'static str; 2]| {
            let mut files = files.into_iter();
            files.find(|file| root.join(file).is_file())
        };
        let theirs = first(RULES_FILES);
        let rules = match theirs {
            None => vec![Rules::Ours],
            Some(file) => vec![Rules::Theirs(file), Rules::OursBeside(file)],
        };
        self.rules = [theirs, first(IGNORE_FILES)]
            .into_iter()
            .flatten()
            .map(str::to_owned)
            .collect();
        self.reads_all_names = theirs.is_some_and(|file| {
            let theirs = std::fs::read_to_string(root.join(file)).unwrap_or_default();
            let theirs: String = theirs.split_whitespace().collect();
            !theirs.contains("useDefault=true")
        });
        let scratch = Scratch::new();
        for rules in rules {
            let mut command = betterleaks(program, root, commits, rules, limit);
            if let Ok(scratch) = &scratch {
                command.env("TMPDIR", &scratch.0);
            }
            let ended = match run(command, limit) {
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
        if theirs.is_some() {
            // What it would find without the rules of the repository. They
            // are followed all the same, and it is no trouble if this is not
            // known: those rules are named.
            let mut command = betterleaks(program, root, commits, Rules::Ours, limit);
            if let Ok(scratch) = &scratch {
                command.env("TMPDIR", &scratch.0);
            }
            let without = run(command, limit).ok();
            let without = without.and_then(|ended| read_report(&ended.written));
            let place = |leak: &Leak| (leak.commit.clone(), leak.path.clone(), leak.line);
            let found: BTreeSet<_> = self.found.iter().map(place).collect();
            let without: BTreeSet<_> = without.iter().flatten().map(place).collect();
            self.left_out = without.difference(&found).count();
        }
    }

    /// `env` is the environment of the script, or empty for that of the
    /// daemon.
    fn with_script(
        &mut self,
        script: &Path,
        root: &Path,
        commits: &[String],
        env: &[(String, String)],
        limit: Limit,
    ) {
        let mut command = Command::new(script);
        if !env.is_empty() {
            command.env_clear().envs(env.iter().cloned());
        }
        for variable in REPOSITORY_VARIABLES {
            command.env_remove(variable);
        }
        command
            .args(commits)
            .current_dir(root)
            .env(REPOSITORY_VARIABLE, root);
        let ended = match run(command, limit) {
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

    /// Goes through what the commits add, once more: for the words of the
    /// user, and with `by_betterleaks` for what it did not read.
    fn read_through(
        &mut self,
        words: &[String],
        by_betterleaks: bool,
        read: impl FnOnce(&mut dyn FnMut(&str, Added<'_>)) -> Result<(), GitError>,
    ) {
        // Betterleaks can leave the prefix of git on a file that conflicted.
        let mut prefixed: BTreeSet<String> = (self.found.iter())
            .filter(|leak| leak.path.starts_with("b/"))
            .map(|leak| leak.path.clone())
            .collect();
        let mut to_correct = BTreeSet::new();
        let mut each = |commit: &str, added: Added<'_>| {
            if self.found.len() < MOST_FOUND {
                self.found.extend(word_in(words, commit, added));
            }
            match added {
                Added::Path(path) if by_betterleaks => {
                    if !self.reads_all_names && is_passed_over(path) {
                        self.unread.insert((is_ordinary(path), path.to_owned()));
                    }
                    prefixed.remove(path);
                    let with_prefix = format!("b/{path}");
                    if prefixed.contains(&with_prefix) {
                        to_correct.insert(with_prefix);
                    }
                }
                Added::Unread(path) if by_betterleaks => {
                    self.unread.insert((is_ordinary(path), path.to_owned()));
                }
                _ => {}
            }
        };
        if let Err(error) = read(&mut each) {
            let what = if words.is_empty() {
                "what was not read is not known"
            } else {
                "your own words were not looked for everywhere"
            };
            self.trouble.push(format!("{what}: {error}"));
        }
        // One that it opened, as an archive, was read.
        self.unread.retain(|(_, path)| {
            let inside = format!("{path}!");
            !(self.found.iter()).any(|leak| leak.path.starts_with(&inside))
        });
        to_correct.retain(|path| prefixed.contains(path));
        for leak in &mut self.found {
            if to_correct.contains(&leak.path) {
                leak.path.drain(..2);
            }
        }
    }

    /// Takes out the names that would tell a word of the user: the commit is
    /// all that says where it is.
    fn hide(&mut self, words: &[String]) {
        let tells = |path: &str| {
            let path = path.to_lowercase();
            words.iter().any(|word| path.contains(word))
        };
        for leak in &mut self.found {
            if tells(&leak.path) {
                (leak.path, leak.line) = (String::new(), 0);
            }
        }
        self.unread = std::mem::take(&mut self.unread)
            .into_iter()
            .map(|(ordinary, path)| {
                if tells(&path) {
                    (ordinary, "a file named with a word of yours".to_owned())
                } else {
                    (ordinary, path)
                }
            })
            .collect();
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
        if more > 0 {
            // A password is not left out for an address.
            self.found.sort_by_key(|leak| is_about_someone(&leak.kind));
            self.found.truncate(MOST_TOLD);
            self.found.sort();
        }
        let count = |count: usize| count.try_into().unwrap_or(u32::MAX);
        let unusual = self.unread.iter().filter(|(ordinary, _)| !ordinary).count();
        let unread = self.unread.iter().take(MOST_UNREAD);
        let more_unread = self.unread.len().saturating_sub(MOST_UNREAD);
        Leaks {
            looked,
            found: self.found,
            more: count(more),
            trouble: self.trouble.join("; "),
            head: String::new(),
            rules: self.rules,
            unread: unread
                .map(|(_, path)| shown(path, PATH_CHARACTERS))
                .collect(),
            more_unread: count(more_unread),
            unusual: count(unusual),
            left_out: count(self.left_out),
        }
    }
}

const COUNTLESS: &str = "more than can be listed";
/// What the kinds of the words of the user start with.
const WORD: &str = "word of yours";

/// Something was found, and it is not told what.
fn countless() -> Leak {
    Leak {
        kind: COUNTLESS.to_owned(),
        ..Leak::default()
    }
}

pub(crate) fn is_countless(leak: &Leak) -> bool {
    leak.kind == COUNTLESS
}

/// Whether a kind is not that of a password or a key: an address, a home
/// directory, a word of the user.
pub(crate) fn is_about_someone(kind: &str) -> bool {
    KINDS.iter().any(|(_, ours)| *ours == kind) || kind.starts_with(WORD)
}

/// Whether this is the name of a commit, in full or in part.
pub(crate) fn is_commit(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Where a word of the user is, if this has one.
fn word_in(words: &[String], commit: &str, added: Added<'_>) -> Option<Leak> {
    let (text, path, line, kind) = match added {
        Added::Message(text) => (text, "", 0, "word of yours, in a commit message"),
        Added::Path(path) => (path, "", 0, "word of yours, in the name of a file"),
        // It has one, which is looked at.
        Added::Unread(_) => return None,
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
        let leaks = self.leaks_of(&known, &commits, &asked.env);
        Ok(Leaks { head, ..leaks })
    }

    /// The same for worktrees that are merged at once: what was tested, less
    /// what the user was told of. `env` is the environment of the script that
    /// looks, if there is one.
    pub(crate) fn leaks_of_merge(&self, merge: &Merge, env: &[(String, String)]) -> Leaks {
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
        self.leaks_of(&known, &commits, env)
    }

    /// What the commits add that `commits` stand for, as `git log` takes
    /// them.
    fn leaks_of(&self, known: &Known, commits: &[String], env: &[(String, String)]) -> Leaks {
        if !self.looks_for_leaks(known) {
            return Leaks {
                looked: Looked::Off,
                ..Leaks::default()
            };
        }
        self.look_at(known, commits, env, LONGEST)
    }

    /// Who looks in a repository, when something is to be looked at.
    pub(crate) fn who_looks(&self, root: &Path) -> Looked {
        if is_executable(&root.join(SCAN_SCRIPT)) {
            Looked::WithScript
        } else if self.leak_tools.found_betterleaks().is_some() {
            Looked::WithBetterleaks
        } else {
            Looked::WithoutScanner
        }
    }

    /// The same as [`Self::leaks_of`], whether it was turned off or not, for
    /// so long at most.
    pub(crate) fn look_at(
        &self,
        known: &Known,
        commits: &[String],
        env: &[(String, String)],
        longest: Duration,
    ) -> Leaks {
        let root = &known.path;
        let script = root.join(SCAN_SCRIPT);
        let program = self.leak_tools.found_betterleaks();
        let looked = self.who_looks(root);
        let mut finding = Finding::default();
        if commits.is_empty() {
            return finding.told(looked);
        }
        let limit = Limit::of(longest);
        match (looked, program) {
            (Looked::WithScript, _) => finding.with_script(&script, root, commits, env, limit),
            (_, Some(program)) => finding.with_betterleaks(program, root, commits, limit),
            _ => {}
        }
        let words = self.leak_tools.read_words().unwrap_or_else(|why| {
            finding.trouble.push(why);
            Vec::new()
        });
        let by_betterleaks = looked == Looked::WithBetterleaks;
        if by_betterleaks || !words.is_empty() {
            finding.read_through(&words, by_betterleaks, |each| {
                self.git.added(root, commits, limit.left(), each)
            });
        }
        finding.hide(&words);
        finding.told(looked)
    }

    fn looks_for_leaks(&self, known: &Known) -> bool {
        known.leaks && self.leaks_on()
    }

    /// Whether they are looked for on this computer. They are unless the user
    /// turned it off.
    pub(crate) fn leaks_on(&self) -> bool {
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
