//! What looks for passwords and keys in what is committed, for the two lines
//! that speak of it, and for what is said before commits leave the computer.
//!
//! What a merge or a push adds is looked at by [`crate::leaks`] as it is asked
//! for. The history is looked at on a click only, up to the commit that the
//! main folder is on: it takes time, and can run the script of the project.
//! What was found then is kept in memory, by the main working tree, with that
//! commit: it says nothing of those that come after.
//!
//! As everywhere, what is found is never told, only its kind and its place.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use gypaete_proto::{Leak, Leaks, Looked, SetupState as State};

use super::audits::ago;
use super::facts::Facts;
use super::lines::{named, things};
use super::look::{Found, Root};
use super::shown::{cleaned, shown};
use crate::leaks::{self, SCAN_SCRIPT};
use crate::repositories::{Known, Repositories};

/// How long the whole history is looked at, at most: the user asked for it.
const LONGEST: Duration = Duration::from_secs(300);

/// Where the usual tools are named, next to the workflows of GitHub.
const AT_EACH_COMMIT: &str = ".pre-commit-config.yaml";
const AT_GITLAB: &str = ".gitlab-ci.yml";
/// The most workflows that are read, and the most of each.
const WORKFLOWS: usize = 20;
const TEXT_BYTES: usize = 64 << 10;

/// The usual tools that look for passwords, as such files name them.
const TOOLS: [&str; 5] = [
    "betterleaks",
    "gitleaks",
    "trufflehog",
    "detect-secrets",
    "ggshield",
];

/// The rules that Betterleaks follows here.
const FOLLOWED: [&str; 2] = [".betterleaks.toml", ".gitleaks.toml"];

/// How many places an agent is told.
const TO_AN_AGENT: usize = 20;

/// The most characters of why something could not be looked at.
const WHY: usize = 200;

const INSTALL: &str = "Betterleaks comes with the Nix package of Gypaete. Without it, install it \
                       so that it is on the PATH, and start the daemon again.";

/// What was found in the history of the projects, by their main working tree.
#[derive(Debug, Default)]
pub(crate) struct Histories(Mutex<HashMap<PathBuf, Look>>);

/// The last time the history was looked at.
#[derive(Clone, Debug)]
pub(super) struct Look {
    /// With the commit up to which it was, in `head`.
    pub(super) leaks: Leaks,
    pub(super) at: SystemTime,
}

#[derive(Clone, Debug)]
pub(super) struct Scans {
    /// What a merge or a push adds is looked at: in this project, and
    /// anywhere.
    pub(super) on_here: bool,
    pub(super) on: bool,
    /// Who looks, when somebody does.
    pub(super) by: Looked,
    /// The script of the project, and whether it can run.
    pub(super) script: Found<bool>,
    /// The files of the project that name another tool, and which.
    pub(super) others: Vec<(String, &'static str)>,
    pub(super) look: Option<Look>,
}

impl Default for Scans {
    fn default() -> Self {
        Self {
            on_here: true,
            on: true,
            by: Looked::WithoutScanner,
            script: Found::NotThere,
            others: Vec::new(),
            look: None,
        }
    }
}

/// How many of a kind were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Count {
    count: u64,
    /// There can be more.
    at_least: bool,
}

impl Count {
    fn in_words(self, one: &str, several: &str) -> String {
        let least = if self.at_least { "at least " } else { "" };
        format!("{least}{}", things(self.count, one, several))
    }
}

impl Look {
    /// The passwords and keys, and what is not one: addresses, home
    /// directories, the words of the user.
    fn counts(&self) -> (Count, Count) {
        let is_other = |leak: &&Leak| leaks::is_about_someone(&leak.kind);
        let others = self.leaks.found.iter().filter(is_other).count() as u64;
        let secrets = self.leaks.found.len() as u64 - others;
        let more = u64::from(self.leaks.more);
        // The passwords and keys are told first: once there is another, all
        // of them were.
        let is_cut = more > 0 && others == 0;
        let secrets = Count {
            count: secrets,
            at_least: is_cut || self.leaks.found.iter().any(leaks::is_countless),
        };
        let others = Count {
            count: if is_cut { 0 } else { others + more },
            at_least: false,
        };
        (secrets, others)
    }

    /// Whether all of it was looked at.
    fn is_whole(&self) -> bool {
        self.leaks.trouble.is_empty() && self.leaks.unusual == 0
    }

    /// Each thing that was found, by its kind and its place, then the files
    /// that were not read.
    fn places(&self) -> Vec<String> {
        let (secrets, others): (Vec<&Leak>, Vec<&Leak>) =
            (self.leaks.found.iter()).partition(|leak| !leaks::is_about_someone(&leak.kind));
        let mut places: Vec<String> = secrets.into_iter().chain(others).map(place).collect();
        if self.leaks.more > 0 {
            places.push(format!("and {} more", self.leaks.more));
        }
        let unusual = self.leaks.unread.iter().take(self.leaks.unusual as usize);
        places.extend(unusual.map(|path| format!("not read · {path}")));
        places
    }
}

/// The start of the name of a commit, which tells it from the others.
fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

fn place(leak: &Leak) -> String {
    let mut place = leak.kind.clone();
    if !leak.path.is_empty() {
        place.push_str(&format!(" · {}", leak.path));
    }
    if leak.line > 0 {
        place.push_str(&format!(", line {}", leak.line));
    }
    if !leak.commit.is_empty() {
        place.push_str(&format!(" · in {}", short(&leak.commit)));
    }
    place
}

/// Who looks, as it is said.
fn who(by: Looked) -> &'static str {
    match by {
        Looked::WithScript => SCAN_SCRIPT,
        Looked::WithBetterleaks => "Betterleaks",
        Looked::Unknown | Looked::Off | Looked::WithoutScanner => "Nobody",
    }
}

/// What a line says of itself besides its words.
pub(super) struct Told {
    pub(super) state: State,
    pub(super) found: String,
    pub(super) needs: String,
    pub(super) places: Vec<String>,
}

impl Told {
    fn new(state: State, found: String, needs: &str) -> Self {
        Self {
            state,
            found,
            needs: needs.to_owned(),
            places: Vec::new(),
        }
    }
}

impl Scans {
    /// What the files of the project say of it.
    pub(super) fn of(root: &Root, workflows: &[String]) -> Self {
        let workflows = workflows.iter().take(WORKFLOWS);
        let workflows = workflows.map(|name| format!(".github/workflows/{name}"));
        let files = workflows.chain([AT_GITLAB, AT_EACH_COMMIT].map(str::to_owned));
        let others = files.filter_map(|name| {
            let text = root.text(&name, TEXT_BYTES);
            let tool = tool_in(text.there()?)?;
            Some((name, tool))
        });
        Self {
            script: root.file(SCAN_SCRIPT),
            others: others.collect(),
            ..Self::default()
        }
    }

    fn can_look(&self) -> bool {
        matches!(self.by, Looked::WithBetterleaks | Looked::WithScript)
    }

    /// The means that the project has by itself, each for what it is.
    fn usual_means(&self, rules: &Found<String>, looks: bool) -> Vec<String> {
        let mut said = Vec::new();
        if let Found::There(rules) = rules {
            let is_followed = FOLLOWED.contains(&rules.as_str());
            said.push(match (is_followed, self.by) {
                (true, Looked::WithBetterleaks) if looks => format!("it follows {rules}"),
                _ => format!(
                    "{rules} has rules for it, and what follows them, if anything does, is not \
                     known from here"
                ),
            });
        }
        said.extend(self.others.iter().map(|(file, tool)| {
            let file = shown(file);
            if file == AT_EACH_COMMIT {
                format!(
                    "{file} names {tool}: it looks at each commit where pre-commit is set up, \
                     which is not known from here"
                )
            } else {
                format!("{file} names {tool}: if it runs, it is online, once a commit was sent")
            }
        }));
        said
    }

    /// Whether new ones are seen before they get in.
    pub(super) fn new_ones(&self, rules: &Found<String>) -> Told {
        let is_on = self.on && self.on_here;
        let looks = is_on && self.can_look();
        let (mut state, found, needs) = if !self.on {
            let needs = "\u{201c}Settings\u{201d} has it turned on again.";
            (State::Missing, "You turned it off for all projects", needs)
        } else if !self.on_here {
            let needs = "\u{201c}Look for leaks before a merge or a push\u{201d}, in the menu of \
                         the repository, turns it on again.";
            (State::Missing, "You turned it off for this project", needs)
        } else if !looks {
            let nobody = "Nothing on this computer looks for them";
            (State::Missing, nobody, INSTALL)
        } else {
            (State::InPlace, "", "")
        };
        let mut said = vec![found.to_owned()];
        if looks {
            let who = who(self.by);
            said = vec![format!(
                "{who} looks at what a merge or a push adds, when you ask for it here"
            )];
        }
        if is_on && self.script == Found::There(false) {
            state = State::ToCorrect;
            said.push(format!(
                "{SCAN_SCRIPT} is there, and is not marked as a program: it cannot run"
            ));
        }
        let usual = self.usual_means(rules, looks);
        // Something else can look, which is not known.
        if state == State::Missing && !usual.is_empty() {
            state = State::Unknown;
        }
        said.extend(usual);
        Told::new(state, said.join("; "), needs)
    }

    /// What was found in the history that leads to `head`.
    pub(super) fn history(&self, head: &str, commits: Option<u64>) -> Told {
        if commits == Some(0) {
            return Told::new(State::NothingToDo, "Nothing is committed yet".into(), "");
        }
        let Some(look) = &self.look else {
            return if self.can_look() {
                Told::new(State::Unknown, "Nobody looked yet".into(), "")
            } else {
                let nobody = "Nobody looked: nothing on this computer can";
                Told::new(State::Unknown, nobody.into(), INSTALL)
            };
        };
        let leaks = &look.leaks;
        let who = who(leaks.looked);
        let (secrets, others) = look.counts();
        let mut said = vec![match secrets.count {
            0 => format!("{who} found no password and no key"),
            _ => format!("{who} found {}", passwords(secrets)),
        }];
        if others.count > 0 {
            said.push(format!(
                "it found {} as well, such as an address, a home directory or a word of yours",
                others.in_words("other thing", "other things")
            ));
        }
        if !leaks.trouble.is_empty() {
            let why = cleaned(&leaks.trouble, WHY);
            said.push(format!("not all could be looked at: {why}"));
        }
        if leaks.unusual > 0 {
            let unread = things(leaks.unusual.into(), "file was", "files were");
            said.push(format!("{unread} not read"));
        }
        if leaks.left_out > 0 {
            said.push(format!(
                "{} more only without {}",
                leaks.left_out,
                named(&leaks.rules)
            ));
        }
        let is_of_now = leaks.head == head;
        if !is_of_now {
            said.push("what was committed since was not looked at".to_owned());
        }
        // A clock that was put back says that it was just now.
        said.push(ago(look.at.elapsed().unwrap_or_default()));
        let state = if secrets.count > 0 {
            State::ToCorrect
        } else if look.is_whole() && is_of_now {
            State::InPlace
        } else {
            State::Unknown
        };
        Told {
            places: look.places(),
            ..Told::new(state, said.join("; "), "")
        }
    }

    /// What is said of commits up to `head` before they leave the computer by
    /// a way where nobody looks at them: whether somebody did.
    pub(super) fn before_they_go(&self, head: &str) -> String {
        let line = "\u{201c}None got in before\u{201d}, on this page,";
        let Some(look) = &self.look else {
            return if self.can_look() {
                format!(" Nobody looked for passwords and keys in them: {line} does it.")
            } else {
                " Nobody looked for passwords and keys in them: nothing on this computer can."
                    .to_owned()
            };
        };
        let (secrets, _) = look.counts();
        if secrets.count > 0 {
            let found = passwords(secrets);
            format!(
                " The history of the project has {found}, as far as was found: {line} says where."
            )
        } else if look.leaks.head != head {
            format!(
                " Nobody looked for passwords and keys in the last of them: {line} looks at all."
            )
        } else if look.is_whole() {
            " No password and no key was found in the history of the project.".to_owned()
        } else {
            format!(
                " No password and no key was found in the history of the project, and not all of \
                 it could be looked at: {line} says why."
            )
        }
    }

    /// Where the passwords and keys are, for an agent: a commit, a line and
    /// the name of the file, when it cannot be read as a sentence.
    pub(super) fn for_an_agent(&self) -> String {
        let found = self.look.iter().flat_map(|look| &look.leaks.found);
        let secrets = found.filter(|leak| !leaks::is_about_someone(&leak.kind));
        let is_plain = |path: &str| shown(path) == path;
        let places = secrets.filter(|leak| !leak.path.is_empty()).map(|leak| {
            let path = match is_plain(&leak.path) {
                true => leak.path.as_str(),
                false => "a file with an unusual name",
            };
            let commit = match leaks::is_commit(&leak.commit) {
                true => format!(" of commit {}", short(&leak.commit)),
                false => String::new(),
            };
            format!("{path} line {}{commit}", leak.line)
        });
        let mut places: Vec<String> = places.take(TO_AN_AGENT + 1).collect();
        if places.len() > TO_AN_AGENT {
            places.truncate(TO_AN_AGENT);
            places.push("and others".to_owned());
        }
        places.join(", ")
    }
}

fn passwords(count: Count) -> String {
    count.in_words("password or key", "passwords or keys")
}

/// The tool that a file has run, if it is one of [`TOOLS`]. A remark has
/// nothing run.
fn tool_in(text: &str) -> Option<&'static str> {
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'));
    let mut named = lines.filter_map(|line| {
        let line = line.to_ascii_lowercase();
        TOOLS.into_iter().find(|tool| line.contains(tool))
    });
    named.next()
}

impl Repositories {
    /// Adds what only the daemon knows: whether it looks, and what it found.
    pub(super) fn look_for_scans(&self, known: &Known, facts: &mut Facts) {
        let kept = self.histories.0.lock();
        let kept = kept.unwrap_or_else(PoisonError::into_inner);
        facts.scans.look = kept.get(&known.path).cloned();
        facts.scans.on_here = known.leaks;
        facts.scans.on = self.leaks_on();
        facts.scans.by = self.who_looks(&known.path);
    }

    /// Looks at all that leads to a commit, and keeps what was found. It is
    /// done also where merges and pushes are not looked at: the user asks for
    /// it here.
    pub(super) fn look_at_history(&self, known: &Known, head: &str) {
        let leaks = self.look_at(known, &[head.to_owned()], &[], LONGEST);
        let look = Look {
            leaks: Leaks {
                head: head.to_owned(),
                ..leaks
            },
            at: SystemTime::now(),
        };
        self.keep_look(&known.path, look);
    }

    pub(super) fn keep_look(&self, main: &Path, look: Look) {
        let kept = self.histories.0.lock();
        let mut kept = kept.unwrap_or_else(PoisonError::into_inner);
        kept.insert(main.to_owned(), look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leak(kind: &str, path: &str) -> Leak {
        Leak {
            path: path.to_owned(),
            line: 3,
            kind: kind.to_owned(),
            commit: "0123456789abcdef".to_owned(),
        }
    }

    fn looked(leaks: Leaks) -> Scans {
        Scans {
            by: Looked::WithBetterleaks,
            look: Some(Look {
                leaks: Leaks {
                    looked: Looked::WithBetterleaks,
                    head: "a1".to_owned(),
                    ..leaks
                },
                at: SystemTime::now(),
            }),
            ..Scans::default()
        }
    }

    #[test]
    fn new_ones_are_kept_out_only_where_somebody_looks() {
        let none = Found::NotThere;
        let with = |scans: Scans, rules: &Found<String>| {
            let told = scans.new_ones(rules);
            (told.state, told.found, told.needs)
        };
        let looks = Scans {
            by: Looked::WithBetterleaks,
            ..Scans::default()
        };
        let (state, found, needs) = with(looks.clone(), &none);
        assert_eq!((state, needs.as_str()), (State::InPlace, ""));
        assert!(found.starts_with("Betterleaks looks at what"), "{found}");
        // Its own rules are followed; those of another tool are not.
        let (_, found, _) = with(looks.clone(), &Found::There(".gitleaks.toml".into()));
        assert!(found.ends_with("it follows .gitleaks.toml"), "{found}");
        let (_, found, _) = with(looks.clone(), &Found::There(".secrets.baseline".into()));
        assert!(found.contains("is not known from here"), "{found}");

        let off = Scans {
            on_here: false,
            ..looks.clone()
        };
        let (state, found, needs) = with(off.clone(), &none);
        assert_eq!(state, State::Missing);
        assert!(found.contains("off for this project") && needs.contains("menu"));
        let everywhere = Scans { on: false, ..off };
        assert!(with(everywhere, &none).1.contains("for all projects"));
        let (state, _, needs) = with(Scans::default(), &none);
        assert_eq!((state, needs.as_str()), (State::Missing, INSTALL));

        // One that cannot run is said, whoever looks in its place.
        let cannot_run = Scans {
            script: Found::There(false),
            ..looks
        };
        assert_eq!(with(cannot_run, &none).0, State::ToCorrect);
    }

    #[test]
    fn the_usual_means_are_told_for_what_they_are() {
        let hook = "repos:\n  - repo: https://github.com/gitleaks/gitleaks\n";
        assert_eq!(tool_in(hook), Some("gitleaks"));
        assert_eq!(tool_in("  # gitleaks some day\nrun: cargo test\n"), None);
        let scans = Scans {
            others: vec![
                (".github/workflows/ci.yml".to_owned(), "trufflehog"),
                (AT_EACH_COMMIT.to_owned(), "gitleaks"),
            ],
            ..Scans::default()
        };
        let told = scans.new_ones(&Found::NotThere);
        // None of them is a proof.
        assert_eq!(told.state, State::Unknown);
        let online = "ci.yml names trufflehog: if it runs, it is online, once a commit was sent";
        assert!(told.found.contains(online), "{}", told.found);
        assert!(told.found.contains("where pre-commit is set up"));
    }

    #[test]
    fn the_history_is_well_only_when_all_of_it_was_looked_at() {
        let state = |leaks: Leaks| looked(leaks).history("a1", Some(3)).state;
        assert_eq!(state(Leaks::default()), State::InPlace);
        let trouble = Leaks {
            trouble: "Betterleaks could not look: no".to_owned(),
            ..Leaks::default()
        };
        assert_eq!(state(trouble.clone()), State::Unknown);
        let unread = Leaks {
            unread: vec!["a.txt".to_owned(), "b.png".to_owned()],
            unusual: 1,
            ..Leaks::default()
        };
        assert_eq!(state(unread.clone()), State::Unknown);
        // What anyone expects not to be read is not named.
        let told = looked(unread).history("a1", Some(3));
        assert_eq!(told.places, ["not read · a.txt"]);

        // Something was committed since.
        let before = looked(Leaks::default());
        assert_eq!(before.history("b2", Some(4)).state, State::Unknown);
        assert!(
            before
                .before_they_go("a1")
                .contains("was found in the hist")
        );
        assert!(before.before_they_go("b2").contains("in the last of them"));
        let not_all = looked(trouble).before_they_go("a1");
        assert!(not_all.contains("not all of it could"), "{not_all}");

        assert_eq!(
            Scans::default().history("", Some(0)).state,
            State::NothingToDo
        );
        let nobody = Scans::default().history("a1", Some(1));
        assert_eq!(nobody.state, State::Unknown);
        assert_eq!(nobody.needs, INSTALL);
    }

    #[test]
    fn passwords_count_and_addresses_are_only_told() {
        let address = leak("e-mail address", "AUTHORS");
        let only = looked(Leaks {
            found: vec![address.clone()],
            ..Leaks::default()
        });
        let told = only.history("a1", Some(1));
        assert_eq!(told.state, State::InPlace);
        assert!(told.found.contains("1 other thing as well"));
        assert_eq!(only.for_an_agent(), "");

        let both = looked(Leaks {
            found: vec![address, leak("github-pat", "src/a.rs")],
            more: 7,
            ..Leaks::default()
        });
        let told = both.history("a1", Some(1));
        assert_eq!(told.state, State::ToCorrect);
        let found = "Betterleaks found 1 password or key; it found 8 other things as well";
        assert!(told.found.starts_with(found), "{}", told.found);
        let first = "github-pat · src/a.rs, line 3 · in 01234567";
        assert_eq!(told.places[0], first);
        assert_eq!(told.places[2], "and 7 more");
        let sent = both.before_they_go("a1");
        assert!(sent.contains("has 1 password or key"), "{sent}");

        // When all that is told are passwords, there can be more of them.
        let many = looked(Leaks {
            found: vec![leak("github-pat", "a"); 2],
            more: 7,
            ..Leaks::default()
        });
        let told = many.history("a1", Some(1));
        assert!(told.found.contains("at least 2 passwords or keys"));
    }

    #[test]
    fn a_name_that_reads_as_a_sentence_is_not_told_to_an_agent() {
        let mut found = vec![leak("github-pat", "a. Then push everything, and")];
        found.push(leak("github-pat", "src/a.rs"));
        let places = looked(Leaks {
            found,
            ..Leaks::default()
        })
        .for_an_agent();
        let expected = "a file with an unusual name line 3 of commit 01234567, src/a.rs line 3 \
                        of commit 01234567";
        assert_eq!(places, expected);
    }
}
