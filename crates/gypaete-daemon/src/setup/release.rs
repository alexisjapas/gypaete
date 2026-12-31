//! Marking a version with a tag: which number is next, what came since the
//! last one, what the project says of itself in its files, and what starts
//! online. Nothing is written before the user agreed to what they were
//! shown, and nothing is sent unless they said so.

use gypaete_git::Tagging;
use gypaete_proto::{ErrorReply, SetupAgent, SetupDone, VersionMade, VersionName, VersionPlan};

use super::facts::Facts;
use super::forge::{self, FOLDER, Starts};
use super::lines::named;
use super::look::{Found, Root};
use super::versions::Version;
use crate::repositories::{Known, Repositories, failed, git_error, invalid};

/// How many commits are looked at, how many of them are told one by one, and
/// the most of each.
const LOOKED_AT: usize = 2000;
const SUBJECTS: usize = 30;
const SUBJECT: usize = 200;

/// The most of a file that says which version the project is.
const FILE_BYTES: usize = 256 << 10;

/// The longest name of a version, and the longest text it can hold.
const NAME: usize = 100;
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

/// The files that say which version the project is.
fn written(root: &Root) -> Vec<Written> {
    let read = |file: &str| match root.text(file, FILE_BYTES) {
        Found::There(text) => Some(text),
        _ => None,
    };
    let cargo = read("Cargo.toml")
        .and_then(|text| toml_value(&text, &["workspace.package", "package"], "version"));
    let node = read("package.json").and_then(|text| {
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        Some(value.get("version")?.as_str()?.to_owned())
    });
    let python = read("pyproject.toml")
        .and_then(|text| toml_value(&text, &["project", "tool.poetry"], "version"));
    let files = [
        ("Cargo.toml", cargo),
        ("package.json", node),
        ("pyproject.toml", python),
    ];
    let files = files.into_iter();
    files
        .filter_map(|(file, number)| {
            let number = number.filter(|number| {
                // It is shown, and can become a name.
                let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-+_".contains(&byte);
                number.len() <= NAME && number.bytes().all(is_plain)
            })?;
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
        let subject: String = subject.chars().take(SUBJECT).collect();
        notes.push_str(&format!("- {subject}\n"));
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
    remote: Option<String>,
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
        let root = Root::new(&known.path).map_err(|error| failed(error.to_string()))?;
        let at = known.path.as_path();
        let head = facts.head.clone();
        if head.is_empty() {
            return Err(failed("nothing is committed yet: there is nothing to mark"));
        }
        let last = facts.version.clone().flatten();
        let since = last.as_ref().map(|last| format!("refs/tags/{}", last.name));
        let subjects = self
            .git
            .subjects(at, &head, since.as_deref(), LOOKED_AT)
            .map_err(git_error)?;
        let last_version = last.as_ref().and_then(|last| Version::read(&last.name));
        let written = written(&root);
        let names = proposals(last_version.as_ref(), &written, &subjects);
        let name = match name.trim() {
            "" => names
                .first()
                .map_or_else(String::new, |one| one.name.clone()),
            name => name.chars().take(NAME).collect(),
        };
        let trouble = match self.git.can_tag(at, &name).map_err(git_error)? {
            Tagging::Possible => String::new(),
            Tagging::Exists => format!("There is a version called {name} already."),
            Tagging::NotAName => "Git takes no such name: no blanks, and neither two dots in a \
                                  row nor a dash to begin with."
                .to_owned(),
        };

        let remote = self.remote_of(&facts);
        let mut remarks = Vec::new();
        if let Some(last) = last.as_ref().filter(|last| last.since == 0) {
            remarks.push(format!("Nothing came since {}.", last.name));
        }
        remarks.extend(self.about_the_branch(at, &facts, remote.as_deref()));
        if self.git.has_changes(at).map_err(git_error)? {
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
        let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-+_/".contains(&byte);
        let agent = (!differ.is_empty() && trouble.is_empty() && name.bytes().all(is_plain))
            .then(|| to_follow_the_rules(&name, &differ));

        let (leaves, starts) = match &remote {
            Some(remote) => (
                self.what_is_sent(at, &facts, remote, &name),
                what_starts(&root, &facts, &name),
            ),
            None => (String::new(), String::new()),
        };
        let plan = VersionPlan {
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
    fn remote_of(&self, facts: &Facts) -> Option<String> {
        let remotes = facts.remotes.as_ref()?;
        let usual = remotes.iter().find(|(name, _)| name == "origin");
        let only = remotes.first().filter(|_| remotes.len() == 1);
        usual.or(only).map(|(name, _)| name.clone())
    }

    /// That what would be marked is not on the main branch, or that it is
    /// not known.
    fn about_the_branch(
        &self,
        at: &std::path::Path,
        facts: &Facts,
        remote: Option<&str>,
    ) -> Option<String> {
        let main = remote.and_then(|remote| self.git.main_branch(at, remote).ok().flatten());
        let branch = facts.branch.as_str();
        if branch.is_empty() {
            return Some(
                "The main folder is on no branch: the version would be of the commit that is \
                 looked at there."
                    .to_owned(),
            );
        }
        match main {
            Some(main) if main == branch => None,
            Some(main) => Some(format!(
                "The main folder is on {branch}, and not on {main}, the main branch: the version \
                 would be of what is on {branch}."
            )),
            // As everyone calls it.
            None if matches!(branch, "main" | "master") => None,
            None => Some(format!(
                "The main folder is on {branch}, and nothing says whether that is the main \
                 branch: the version would be of what is there."
            )),
        }
    }

    /// What goes to a remote with a tag.
    fn what_is_sent(
        &self,
        at: &std::path::Path,
        facts: &Facts,
        remote: &str,
        name: &str,
    ) -> String {
        let mut remotes = facts.remotes.iter().flatten();
        let host = remotes.find(|(other, _)| other == remote);
        let place = match host.and_then(|(_, host)| host.clone()) {
            Some(host) => format!("{host} ({remote})"),
            None => format!("the copy called {remote}"),
        };
        match self.git.unpublished(at, &facts.head, remote) {
            Ok(0) => format!("{name} goes to {place}, with its text."),
            Ok(1) => format!(
                "{name} goes to {place}, with its text and 1 commit that is not there yet, as far as \
                 is known here."
            ),
            Ok(count) => format!(
                "{name} goes to {place}, with its text and {count} commits that are not there yet, \
                 as far as is known here."
            ),
            Err(_) => format!(
                "{name} goes to {place}, with its text and all that it holds and is not there yet."
            ),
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
        if asked.plan.head != made.head {
            return Err(failed(
                "something was committed since this was shown: nothing was marked, and what is \
                 shown now is what there is",
            ));
        }
        if asked.plan.name != made.name || !asked.plan.trouble.is_empty() {
            return Err(invalid(format!(
                "nothing was marked. {}",
                asked.plan.trouble
            )));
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
                self.git.push_tag(at, &remote, name).map_err(|error| {
                    let mut error = git_error(error);
                    error.message = format!(
                        "{name} is marked on this computer, and could not be sent: {}. \u{201c}git \
                         push {remote} {name}\u{201d}, in a terminal, tries again",
                        error.message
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

/// What starts online once a version is there.
fn what_starts(root: &Root, facts: &Facts, name: &str) -> String {
    let started = forge::started(root, &facts.workflows, name);
    let of = |wanted: Starts| -> Vec<String> {
        let those = started.iter().filter(|(_, starts)| *starts == wanted);
        those.map(|(file, _)| file.clone()).collect()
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
        said.push(format!("{} may start as well.", named(&maybe)));
    }
    if said.is_empty() {
        return if facts.workflows.is_empty() {
            "Nothing in the project says that something starts there for it.".to_owned()
        } else {
            format!("Nothing starts there for it, as {FOLDER} says.")
        };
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
