//! Marking a version with a tag: which number is next, what came since the
//! last one, what the project says of itself in its files, and what starts
//! online. Nothing is written before the user agreed to what they were
//! shown, and nothing is sent unless they said so.

use std::path::Path;

use gypaete_git::{Remote, Tagging};
use gypaete_proto::{ErrorReply, SetupAgent, SetupDone, VersionMade, VersionName, VersionPlan};

use super::committed::Committed;
use super::facts::{Facts, place};
use super::forge::{self, Starts};
use super::lines::named;
use super::look::Found;
use super::shown::{cleaned, is_plain_version, print_of, shown};
use super::versions::Version;
use crate::repositories::{Known, Repositories, failed, git_error, invalid};

/// How many commits are looked at, how many of them are told one by one, and
/// the most of each.
const LOOKED_AT: usize = 2000;
const SUBJECTS: usize = 30;
const SUBJECT: usize = 200;

/// The most of a file that says which version the project is.
const FILE_BYTES: usize = 256 << 10;

/// The most of a name that is looked at, which is more than one can have.
const NAME: usize = 200;

/// The longest text a version can hold.
const NOTES: usize = 64 << 10;

/// The first version of a project that has none.
const FIRST: &str = "v0.1.0";

/// What a file of the project says its version is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Written {
    file: &'static str,
    number: String,
}

/// The value of `key` in one of the `tables` of a text in TOML, as far as it
/// is written on a line of its own.
fn toml_value(text: &str, tables: &[&str], key: &str) -> Option<String> {
    let mut table = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            table = name.split(']').next().unwrap_or(name).trim();
        } else if tables.contains(&table)
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            let value = value.trim().strip_prefix(['"', '\''])?;
            return Some(value.split(['"', '\'']).next()?.to_owned());
        }
    }
    None
}

/// What the files of a commit say of which version the project is.
fn written(of: Committed<'_>) -> Vec<Written> {
    let files = ["Cargo.toml", "package.json", "pyproject.toml"];
    let Found::There(texts) = of.texts("", &files, FILE_BYTES) else {
        return Vec::new();
    };
    let number = |file: &str, text: &str| match file {
        "Cargo.toml" => toml_value(text, &["workspace.package", "package"], "version"),
        "package.json" => {
            let value: serde_json::Value = serde_json::from_str(text).ok()?;
            Some(value.get("version")?.as_str()?.to_owned())
        }
        _ => toml_value(text, &["project", "tool.poetry"], "version"),
    };
    let files = files.into_iter().zip(texts);
    files
        .filter_map(|(file, text)| {
            // It is shown, and can become a name.
            let number = number(file, text.there()?).filter(|number| is_plain_version(number))?;
            Some(Written { file, number })
        })
        .collect()
}

impl Version {
    fn in_words(&self) -> String {
        format!("{}{}", self.prefix, self.number())
    }

    /// Without what is before the numbers, as files write it.
    fn number(&self) -> String {
        let numbers: Vec<String> = self.numbers.iter().map(u64::to_string).collect();
        format!("{}{}", numbers.join("."), self.suffix)
    }

    /// The one after, where the number at a place is one more.
    fn next_at(&self, at: usize) -> Self {
        let raised = |(place, number): (usize, &u64)| match place.cmp(&at) {
            std::cmp::Ordering::Less => *number,
            std::cmp::Ordering::Equal => number.saturating_add(1),
            std::cmp::Ordering::Greater => 0,
        };
        Self {
            prefix: self.prefix.clone(),
            numbers: self.numbers.iter().enumerate().map(raised).collect(),
            suffix: String::new(),
        }
    }
}

/// How much changed, as the commits say it when they are written in the
/// usual form (`feat: …`, `fix!: …`).
fn weight(subjects: &[String]) -> usize {
    let head = |subject: &String| subject.split_once(':').map(|(head, _)| head.to_owned());
    let mut weight = 0;
    for head in subjects.iter().filter_map(head) {
        let one = match head.as_str() {
            _ if head.ends_with('!') => 2,
            _ if head == "feat" || head.starts_with("feat(") => 1,
            _ => 0,
        };
        weight = weight.max(one);
    }
    weight
}

/// The names that are proposed, the likeliest first.
fn proposals(last: Option<&Version>, written: &[Written], subjects: &[String]) -> Vec<VersionName> {
    let mut names: Vec<VersionName> = Vec::new();
    let mut propose = |name: String, what: String| {
        if !names.iter().any(|known| known.name == name) {
            names.push(VersionName { name, what });
        }
    };
    let prefix = last.map_or("v", |last| last.prefix.as_str());
    // What a file says comes first when it is further than the last one.
    for Written { file, number } in written {
        let version = Version::read(&format!("{prefix}{number}"));
        let is_further = version.as_ref().is_some_and(|version| match last {
            Some(last) => version.is_after(last),
            None => version.numbers.iter().any(|number| *number > 0),
        });
        if is_further {
            propose(format!("{prefix}{number}"), format!("As {file} says"));
        }
    }
    let Some(last) = last else {
        propose(FIRST.to_owned(), "The first one".to_owned());
        return names;
    };
    if !last.suffix.is_empty() {
        let whole = Version {
            suffix: String::new(),
            ..last.clone()
        };
        propose(whole.in_words(), "No longer a trial".to_owned());
    }
    let places = last.numbers.len();
    let words = [
        "Corrections only",
        "Something new",
        "What worked before may not",
    ];
    // Before 1.0, what breaks is a new number in the middle.
    let most = if last.numbers[0] == 0 && places > 2 {
        1
    } else {
        2
    };
    let likely = weight(subjects).min(most).min(places - 1);
    let rest = (0..words.len().min(places)).filter(|raised| *raised != likely);
    for raised in std::iter::once(likely).chain(rest) {
        let next = last.next_at(places - 1 - raised);
        let what = if places < 3 && raised > 0 {
            "A large step"
        } else if places < 3 {
            "The next one"
        } else {
            words[raised]
        };
        propose(next.in_words(), what.to_owned());
    }
    names
}

/// The text a version holds, as it is proposed.
fn notes(name: &str, subjects: &[String]) -> String {
    let mut notes = format!("{name}\n\n");
    for subject in subjects.iter().take(SUBJECTS) {
        notes.push_str(&format!("- {}\n", cleaned(subject, SUBJECT)));
    }
    match subjects.len().saturating_sub(SUBJECTS) {
        0 => {}
        _ if subjects.len() == LOOKED_AT => notes.push_str("- and many more\n"),
        more => notes.push_str(&format!("- and {more} more\n")),
    }
    notes.trim_end().to_owned()
}

/// What is known of a version that is about to be made.
struct Asked {
    known: Known,
    facts: Facts,
    plan: VersionPlan,
    remote: Option<Remote>,
}

impl Repositories {
    /// What marking a version would do. Without a name, the likeliest one is
    /// taken.
    pub(super) fn plan_version(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<VersionPlan, ErrorReply> {
        self.look_at_version(repository, name)
            .map(|asked| asked.plan)
    }

    fn look_at_version(&self, repository: &str, name: &str) -> Result<Asked, ErrorReply> {
        let (known, facts) = self.facts_of(repository)?;
        let at = known.path.as_path();
        let head = facts.head.clone();
        if head.is_empty() {
            return Err(failed("nothing is committed yet: there is nothing to mark"));
        }
        // What is marked is what is committed, whatever the folder has now.
        let committed = Committed {
            git: self.offline(),
            at,
            commit: &head,
        };
        let last = facts.version.clone().flatten();
        let since = last.as_ref().map(|last| format!("refs/tags/{}", last.name));
        let subjects = self
            .offline()
            .subjects(at, &head, since.as_deref(), LOOKED_AT)
            .map_err(git_error)?;
        let last_version = last.as_ref().and_then(|last| Version::read(&last.name));
        let written = written(committed);
        let names = proposals(last_version.as_ref(), &written, &subjects);
        let name = match name.trim() {
            "" => names
                .first()
                .map_or_else(String::new, |one| one.name.clone()),
            name => name.chars().take(NAME).collect(),
        };
        // Such a name can be typed in a terminal as it is.
        let tagging = match is_plain_version(&name) {
            true => self.offline().can_tag(at, &name).map_err(git_error)?,
            false => Tagging::NotAName,
        };
        let trouble = match tagging {
            Tagging::Possible => String::new(),
            Tagging::Exists => format!("There is a version called {name} already."),
            Tagging::NotAName => "Not a name for a version: letters without accents, digits and \
                                  . - + _ / only, and neither two dots in a row nor a dash to \
                                  begin with."
                .to_owned(),
        };

        let remote = self.remote_of(&facts);
        let mut remarks = Vec::new();
        match &last {
            Some(last) if last.is_elsewhere => remarks.push(format!(
                "{} is not on this branch: what is told here is what came since they parted.",
                last.name
            )),
            Some(last) if last.since == 0 => {
                remarks.push(format!("Nothing came since {}.", last.name));
            }
            _ => {}
        }
        if let Some(further) = &facts.further {
            remarks.push(format!(
                "{further} is marked as well, and is not on this branch."
            ));
        }
        let main = remote
            .as_ref()
            .and_then(|remote| self.offline().main_branch(at, &remote.name).ok().flatten());
        remarks.extend(about_the_branch(&facts, main));
        if self.offline().has_changes(at).map_err(git_error)? {
            remarks.push(
                "The main folder has changes that are not committed: they are not in the version."
                    .to_owned(),
            );
        }
        let other = |written: &&Written| {
            let ours = Version::read(&name).map_or_else(|| name.clone(), |it| it.number());
            written.number != ours
        };
        let differ: Vec<&Written> = written.iter().filter(other).collect();
        remarks.extend(
            differ.iter().map(|written| {
                format!("{} says {}, and not {name}.", written.file, written.number)
            }),
        );
        let agent =
            (!differ.is_empty() && trouble.is_empty()).then(|| to_follow_the_rules(&name, &differ));

        let (leaves, starts) = match &remote {
            Some(remote) => {
                let leaves = self.what_is_sent(at, &facts, remote, &name);
                let before = facts.before_a_push();
                (format!("{leaves}{before}"), what_starts(committed, &name))
            }
            None => (String::new(), String::new()),
        };
        let to = remote
            .as_ref()
            .map(|remote| (&remote.name, &remote.addresses));
        let plan = VersionPlan {
            seen: print_of(&(&head, &name, to, &facts.push_hook, &starts)),
            notes: notes(&name, &subjects),
            name,
            names,
            last: last.map(|last| last.name).unwrap_or_default(),
            head,
            branch: facts.branch.clone(),
            remarks,
            trouble,
            leaves,
            starts,
            agent,
        };
        Ok(Asked {
            known,
            facts,
            plan,
            remote,
        })
    }

    /// The remote a tag goes to: the usual one, or the only one there is.
    fn remote_of(&self, facts: &Facts) -> Option<Remote> {
        // One without an address leads nowhere.
        let remotes = facts.remotes.iter().flatten();
        let mut remotes = remotes.filter(|remote| !remote.addresses.is_empty());
        let usual = remotes.clone().find(|remote| remote.name == "origin");
        let only = remotes.next().filter(|_| remotes.next().is_none());
        usual.or(only).cloned()
    }

    /// What goes to a remote with a tag, and to where: all of the places it
    /// has.
    fn what_is_sent(&self, at: &Path, facts: &Facts, remote: &Remote, name: &str) -> String {
        let places: Vec<String> = remote.addresses.iter().map(|it| place(it)).collect();
        let places = format!("{} ({})", named(&places), shown(&remote.name));
        let there = if remote.addresses.len() > 1 {
            // What git knows is of one of them.
            None
        } else {
            self.offline()
                .unpublished(at, &facts.head, &remote.name)
                .ok()
        };
        let sent = match there {
            Some(0) => format!("{name} goes to {places}, with its text."),
            Some(1) => format!(
                "{name} goes to {places}, with its text and 1 commit that is not there yet, as \
                 far as is known here."
            ),
            Some(count) => format!(
                "{name} goes to {places}, with its text and {count} commits that are not there \
                 yet, as far as is known here."
            ),
            None => format!(
                "{name} goes to {places}, with its text and all that it holds and is not there \
                 yet."
            ),
        };
        match there {
            Some(0) => sent,
            _ => sent + &facts.scans.before_they_go(&facts.head),
        }
    }

    /// Marks a version, as the user agreed to it, and sends it if they said
    /// so.
    pub(super) fn make_version(
        &self,
        repository: &str,
        made: &VersionMade,
    ) -> Result<SetupDone, ErrorReply> {
        let asked = self.look_at_version(repository, &made.name)?;
        if asked.plan.name != made.name || !asked.plan.trouble.is_empty() {
            return Err(invalid(format!(
                "nothing was marked. {}",
                asked.plan.trouble
            )));
        }
        if asked.plan.seen != made.seen {
            return Err(failed(
                "what would be marked, where it would go or what that starts changed since it was \
                 shown: nothing was marked, and what is shown now is what there is",
            ));
        }
        let notes = made.notes.trim();
        if notes.len() > NOTES {
            return Err(invalid("the text of the version is too long"));
        }
        let notes = if notes.is_empty() { &made.name } else { notes };
        let remote = match (made.push, asked.remote) {
            (true, None) => {
                return Err(failed(
                    "nothing was marked: the project has no copy online, or several and none \
                     called origin",
                ));
            }
            (true, remote) => remote,
            (false, _) => None,
        };
        let at = asked.known.path.as_path();
        self.git
            .tag(at, &made.name, &asked.facts.head, notes)
            .map_err(git_error)?;
        let name = &made.name;
        let said = match remote {
            None => format!("{name} is marked, on this computer only."),
            Some(remote) => {
                self.git.push_tag(at, &remote.name, name).map_err(|error| {
                    let mut error = git_error(error);
                    // Git goes on to the next place when one refuses.
                    let sent = match remote.addresses.len() {
                        1 => "could not be sent",
                        _ => "may have reached some of the places it goes to, and not all",
                    };
                    error.message = format!(
                        "{name} is marked on this computer, and {sent}: {}. \u{201c}git push {} \
                         {name}\u{201d}, in a terminal, tries again",
                        error.message, remote.name
                    );
                    error
                })?;
                format!("{name} is marked, and is online.")
            }
        };
        Ok(SetupDone {
            said,
            worktree: String::new(),
        })
    }
}

/// That what would be marked is not on the main branch, or that it is not
/// known.
fn about_the_branch(facts: &Facts, main: Option<String>) -> Option<String> {
    if facts.branch.is_empty() {
        return Some(
            "The main folder is on no branch: the version would be of the commit that is looked \
             at there."
                .to_owned(),
        );
    }
    let branch = shown(&facts.branch);
    match main {
        Some(main) if main == facts.branch => None,
        Some(main) => Some(format!(
            "The main folder is on {branch}, and not on {}, the main branch: the version would be \
             of what is on {branch}.",
            shown(&main)
        )),
        // As everyone calls it.
        None if matches!(facts.branch.as_str(), "main" | "master") => None,
        None => Some(format!(
            "The main folder is on {branch}, and nothing says whether that is the main branch: \
             the version would be of what is there."
        )),
    }
}

/// What starts online once a version is there.
fn what_starts(of: Committed<'_>, name: &str) -> String {
    let started = forge::started(of, name);
    let of = |wanted: Starts| -> Vec<String> {
        let those = started.iter().filter(|(_, starts)| *starts == wanted);
        those.map(|(file, _)| shown(file)).collect()
    };
    let (sure, maybe) = (of(Starts::Yes), of(Starts::Maybe));
    let mut said = Vec::new();
    if !sure.is_empty() {
        let starts = if sure.len() == 1 { "starts" } else { "start" };
        said.push(format!(
            "There, {} {starts} for it by {}: what that publishes, others can see at once.",
            named(&sure),
            if sure.len() == 1 {
                "itself"
            } else {
                "themselves"
            }
        ));
    }
    if !maybe.is_empty() {
        let (there, as_well) = match sure.is_empty() {
            true => ("There, ", ""),
            false => ("", " as well"),
        };
        said.push(format!(
            "{there}{} may start for it{as_well}: Gypaete cannot tell.",
            named(&maybe)
        ));
    }
    if said.is_empty() {
        // A service can also be told there, and not in the project.
        return "Nothing in the files of the project starts there for it.".to_owned();
    }
    said.join(" ")
}

/// What an agent is asked when the files of the project say another version.
fn to_follow_the_rules(name: &str, differ: &[&Written]) -> SetupAgent {
    let files: Vec<String> = differ.iter().map(|it| it.file.to_owned()).collect();
    SetupAgent {
        branch: "version".to_owned(),
        request: format!(
            "Prepare this project to be marked as version {name}. The version in {} is another \
             one. Find out how this project numbers its versions, in its instructions, in how \
             versions were made before and in what runs online, and change what has to say the \
             new number: the files, what is made from them, the list of changes if there is one. \
             If its rules say that {name} is not the right number, tell the user. Commit it on \
             this branch. Do not make the tag and do not push: the user does it with Gypaete \
             once this is merged.",
            named(&files)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(last: &str, written: &[(&'static str, &str)], subjects: &[&str]) -> Vec<String> {
        let written: Vec<Written> = written
            .iter()
            .map(|(file, number)| Written {
                file,
                number: (*number).to_owned(),
            })
            .collect();
        let subjects: Vec<String> = subjects.iter().map(|&one| one.to_owned()).collect();
        let last = Version::read(last);
        let proposed = proposals(last.as_ref(), &written, &subjects);
        proposed.into_iter().map(|one| one.name).collect()
    }

    #[test]
    fn the_next_number_is_in_the_form_of_the_last() {
        assert_eq!(names("", &[], &[]), ["v0.1.0"]);
        assert_eq!(
            names("v0.2.9", &[], &["fix: a"]),
            ["v0.2.10", "v0.3.0", "v1.0.0"]
        );
        assert_eq!(names("1.2", &[], &[]), ["1.3", "2.0"]);
        assert_eq!(names("v7", &[], &["feat: a"]), ["v8"]);
        assert_eq!(names("app-1.0.0-rc.2", &[], &[])[0], "app-1.0.0");
        // As the commits say how much changed.
        assert_eq!(names("v1.2.3", &[], &["fix: a", "feat(x): b"])[0], "v1.3.0");
        assert_eq!(names("v1.2.3", &[], &["feat!: a"])[0], "v2.0.0");
        assert_eq!(names("v0.2.3", &[], &["feat!: a"])[0], "v0.3.0");
    }

    #[test]
    fn what_a_file_says_comes_first_when_it_is_further() {
        let cargo = |number: &'static str| [("Cargo.toml", number)];
        assert_eq!(names("v0.2.15", &cargo("0.2.109"), &[])[0], "v0.2.109");
        assert_eq!(names("v0.2.15", &cargo("0.2.15"), &[])[0], "v0.2.16");
        assert_eq!(names("", &cargo("0.4.0"), &[]), ["v0.4.0", "v0.1.0"]);
        // As a project writes it that has no version yet.
        assert_eq!(names("", &cargo("0.0.0"), &[]), ["v0.1.0"]);
    }

    #[test]
    fn the_version_is_read_where_it_is_that_of_the_project() {
        let text = "[package]\nname = \"a\"\nversion.workspace = true\n\n\
                    [dependencies]\nversion = \"9.9.9\"\n\n\
                    [workspace.package] # all\nversion = \"0.3.1\" # it\n";
        let tables = ["workspace.package", "package"];
        assert_eq!(
            toml_value(text, &tables, "version").as_deref(),
            Some("0.3.1")
        );
        assert_eq!(
            toml_value("[package]\nversion = 3\n", &tables, "version"),
            None
        );
    }
}
