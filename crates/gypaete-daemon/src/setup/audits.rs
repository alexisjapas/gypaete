//! Whether what a project uses has known faults: the usual program of its
//! language is asked, when it is there, on a click since it uses the network.
//!
//! A project can say how these programs run, up to which program they start.
//! They are run apart, on a copy of the list of what it uses, or with rules
//! of ours, or are not offered where that is not possible.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use gypaete_proto::SetupState as State;
use serde_json::Value;

use super::facts::{Facts, Uses};
use super::look::{Found, Root};
use super::programs::Programs;

/// The largest list that is read.
const LIST_BYTES: usize = 32 << 20;

/// What was found in what the projects use, by their main working tree. It
/// is not kept from one daemon to the next: faults are found every day.
#[derive(Debug, Default)]
pub(crate) struct Audits(Mutex<HashMap<PathBuf, Asked>>);

#[derive(Clone, Debug)]
struct Asked {
    /// Of the lists that were looked at.
    print: u64,
    state: State,
    found: String,
    at: SystemTime,
}

/// The rules `cargo deny` is given: those of the project could say which list
/// of faults is asked for, and where it is written.
const RULES: &str = "[advisories]\n";

/// A list, and the program that knows what to say of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Audit {
    list: &'static str,
    tool: Tool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    CargoAudit,
    CargoDeny,
    Npm,
    Pnpm,
}

impl Audit {
    /// The command, as one would type it.
    pub(super) fn in_words(self) -> &'static str {
        match self.tool {
            Tool::CargoAudit => "cargo audit",
            Tool::CargoDeny => "cargo deny check advisories",
            Tool::Npm => "npm audit",
            Tool::Pnpm => "pnpm audit",
        }
    }

    /// What it tells the outside.
    pub(super) fn leaves(self) -> &'static str {
        match self.tool {
            Tool::CargoAudit => {
                "The list of known faults is downloaded, and compared here. The names of what the \
                 project uses can be asked of the registry of Rust, to know what was taken back."
            }
            Tool::CargoDeny => {
                "The list of known faults is downloaded, and compared here. What the project uses \
                 and is not on this computer yet is asked for by its name, at the registry of \
                 Rust or where the project says it is."
            }
            Tool::Npm | Tool::Pnpm => {
                "The names and versions of what the project uses go to the npm registry, which \
                 answers with the faults it knows."
            }
        }
    }
}

/// What can be asked about a project with the programs that are there.
pub(super) fn that_can_run(facts: &Facts, programs: &Programs) -> Vec<Audit> {
    let of = |(uses, list): &(Uses, &'static str)| {
        let tool = match uses {
            Uses::Cargo if programs.has("cargo-audit") => Tool::CargoAudit,
            Uses::Cargo
                if !facts.steers_cargo && programs.has("cargo-deny") && programs.has("cargo") =>
            {
                Tool::CargoDeny
            }
            Uses::Npm if programs.has("npm") => Tool::Npm,
            Uses::Pnpm if programs.has("pnpm") => Tool::Pnpm,
            _ => return None,
        };
        Some(Audit { list, tool })
    };
    facts.uses.iter().filter_map(of).collect()
}

/// What tells the lists of a project from what they were before.
fn print_of(root: &Root, uses: &[(Uses, &'static str)]) -> u64 {
    let mut print = DefaultHasher::new();
    for (_, list) in uses {
        list.hash(&mut print);
        root.text(list, LIST_BYTES).there().hash(&mut print);
    }
    print.finish()
}

impl Audits {
    /// What was found the last time, if the project still uses the same.
    pub(super) fn of(
        &self,
        main: &Path,
        root: &Root,
        uses: &[(Uses, &'static str)],
    ) -> Option<(State, String)> {
        let asked = {
            let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            kept.get(main)?.clone()
        };
        if asked.print != print_of(root, uses) {
            return None;
        }
        // A clock that was put back says that it was just now.
        let before = asked.at.elapsed().unwrap_or_default();
        Some((asked.state, format!("{}, {}", asked.found, ago(before))))
    }

    /// Asks each program, and keeps what they found together.
    pub(super) fn ask(
        &self,
        main: &Path,
        audits: &[Audit],
        facts: &Facts,
        programs: &Programs,
    ) -> Result<String, String> {
        let root = Root::new(main).map_err(|error| error.to_string())?;
        let print = print_of(&root, &facts.uses);
        let mut state = State::InPlace;
        let mut found = Vec::new();
        for audit in audits {
            let (theirs, said) = ask(*audit, main, &root, programs)?;
            if theirs == State::ToCorrect {
                state = theirs;
            }
            found.push(said);
        }
        // What nobody looked at is not said to be well.
        let looked_at = |list: &str| audits.iter().any(|audit| audit.list == list);
        let left = facts.uses.iter().filter(|(_, list)| !looked_at(list));
        for (_, list) in left {
            if state == State::InPlace {
                state = State::Unknown;
            }
            found.push(format!("{list} was not looked at"));
        }
        let found = found.join("; ");
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = Asked {
            print,
            state,
            found: found.clone(),
            at: SystemTime::now(),
        };
        kept.insert(main.to_owned(), asked);
        Ok(found)
    }
}

pub(super) fn ago(before: Duration) -> String {
    match before.as_secs() / 86_400 {
        0 => "less than a day ago".to_owned(),
        1 => "a day ago".to_owned(),
        days => format!("{days} days ago"),
    }
}

/// A folder of its own, which goes with it.
struct Apart(PathBuf);

impl Apart {
    fn new() -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "gypaete-audit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ask(
    audit: Audit,
    main: &Path,
    root: &Root,
    programs: &Programs,
) -> Result<(State, String), String> {
    let copied = |name: &str, apart: &Apart| match root.text(name, LIST_BYTES) {
        Found::There(text) => {
            std::fs::write(apart.0.join(name), text).map_err(|error| error.to_string())
        }
        Found::NotThere => Err(format!("{name} is no longer there")),
        Found::CannotTell(why) => Err(format!("{name} {why}")),
    };
    let apart = Apart::new().map_err(|error| error.to_string())?;
    let words = audit.in_words();
    let (answer, counted) = match audit.tool {
        Tool::CargoAudit => {
            copied(audit.list, &apart)?;
            let args = ["audit", "--json", "--file", audit.list];
            let answer = programs.run("cargo-audit", &args, &apart.0)?;
            let counted = by_cargo_audit(&answer.out);
            (answer, counted)
        }
        Tool::CargoDeny => {
            // It asks cargo what the project is made of, which only the
            // project itself says.
            let rules = apart.0.join("deny.toml");
            std::fs::write(&rules, RULES).map_err(|error| error.to_string())?;
            let rules = rules.to_string_lossy();
            let args = ["--locked", "--config", &rules, "check", "advisories"];
            let answer = programs.run("cargo-deny", &args, main)?;
            let said = format!("{}\n{}", answer.out, answer.err);
            let counted = if answer.succeeded {
                Some(Faults::default())
            } else if said.contains("advisories FAILED") {
                Some(Faults {
                    count: None,
                    named: Vec::new(),
                })
            } else {
                None
            };
            (answer, counted)
        }
        Tool::Npm => {
            copied("package.json", &apart)?;
            copied(audit.list, &apart)?;
            let args = ["audit", "--package-lock-only", "--json"];
            let answer = programs.run("npm", &args, &apart.0)?;
            let counted = by_npm(&answer.out);
            (answer, counted)
        }
        Tool::Pnpm => {
            copied(audit.list, &apart)?;
            // What the real one says can ask for another pnpm to be fetched
            // and run.
            std::fs::write(apart.0.join("package.json"), "{ \"private\": true }\n")
                .map_err(|error| error.to_string())?;
            let args = ["audit", "--json", "--ignore-pnpmfile"];
            let answer = programs.run("pnpm", &args, &apart.0)?;
            let counted = by_npm(&answer.out);
            (answer, counted)
        }
    };
    match counted {
        None => Err(format!("{words} could not tell: {}", answer.why())),
        Some(faults) => {
            let (state, mut said) = faults.in_words(words);
            let has_rules = root.file("deny.toml") != Found::NotThere;
            if audit.tool == Tool::CargoDeny && has_rules && state == State::ToCorrect {
                said.push_str(" (what deny.toml leaves aside is counted too)");
            }
            Ok((state, said))
        }
    }
}

/// What a program found: none when `count` is 0, and some when it did not
/// say how many.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Faults {
    count: Option<u64>,
    /// What they are in, some of them.
    named: Vec<String>,
}

impl Default for Faults {
    fn default() -> Self {
        Self {
            count: Some(0),
            named: Vec::new(),
        }
    }
}

impl Faults {
    fn in_words(&self, words: &str) -> (State, String) {
        let within = match self.named.as_slice() {
            [] => String::new(),
            named => format!(", in {}", super::lines::named(named)),
        };
        match self.count {
            Some(0) => (State::InPlace, format!("{words} found none")),
            Some(1) => (State::ToCorrect, format!("{words} found one{within}")),
            Some(count) => (State::ToCorrect, format!("{words} found {count}{within}")),
            None => (State::ToCorrect, format!("{words} found some")),
        }
    }
}

/// How many of them are named.
const NAMED: usize = 5;

fn by_cargo_audit(answer: &str) -> Option<Faults> {
    let answer: Value = serde_json::from_str(answer).ok()?;
    let found = answer.get("vulnerabilities")?;
    let list = found.get("list").and_then(Value::as_array);
    let names = list.into_iter().flatten().filter_map(|one| {
        let name = one.get("package")?.get("name")?.as_str()?;
        Some(name.to_owned())
    });
    let mut named: Vec<String> = names.collect();
    named.sort();
    named.dedup();
    named.truncate(NAMED);
    Some(Faults {
        count: Some(found.get("count")?.as_u64()?),
        named,
    })
}

/// What npm answers, and pnpm as well: how many of each severity.
fn by_npm(answer: &str) -> Option<Faults> {
    let answer: Value = serde_json::from_str(answer).ok()?;
    let counts = answer
        .get("metadata")?
        .get("vulnerabilities")?
        .as_object()?;
    let of = |severity: &str| counts.get(severity).and_then(Value::as_u64).unwrap_or(0);
    let severities = ["info", "low", "moderate", "high", "critical"];
    Some(Faults {
        count: Some(severities.into_iter().map(of).sum()),
        named: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_programs_answer_is_counted() {
        let answer = r#"{"vulnerabilities": {"found": true, "count": 3, "list": [
            {"package": {"name": "time"}}, {"package": {"name": "smallvec"}},
            {"package": {"name": "time"}}]}}"#;
        let faults = by_cargo_audit(answer).expect("an answer");
        let expected = "cargo audit found 3, in smallvec and time".to_owned();
        assert_eq!(faults.in_words("cargo audit"), (State::ToCorrect, expected));
        let none = by_cargo_audit(r#"{"vulnerabilities": {"count": 0, "list": []}}"#);
        assert_eq!(none, Some(Faults::default()));

        let answer = r#"{"metadata": {"vulnerabilities":
            {"info": 0, "low": 1, "moderate": 0, "high": 1, "critical": 0, "total": 2}}}"#;
        assert_eq!(by_npm(answer).and_then(|faults| faults.count), Some(2));
        // An error is not an answer without faults.
        assert_eq!(by_npm(r#"{"error": {"code": "ENOLOCK"}}"#), None);
        assert_eq!(by_cargo_audit("error: no network"), None);
    }
}
