//! What is found in a repository for the lines of its page: files of its main
//! working tree, as they are now, and what git tells without the network.
//! Nothing is decided here, and nothing of the repository is run.

use std::collections::{BTreeSet, HashMap};

use gypaete_git::{Git, GitError, Remote, Worktree};
use gypaete_proto::SetupState;
use gypaete_topics::{Topics, roadmap};

use super::audits::Audits;
use super::committed::Committed;
use super::look::{Found, Root, first};
use super::own::Own;
use super::scans::Scans;
use super::shown::shown;
use super::versions;
use crate::areas::AREAS_FILE;
use crate::combine::CHECK_SCRIPT;
use crate::launcher::Report;
use crate::overview::README_NAMES;
use crate::pictures::{DRAWN_FROM, PICTURES_SCRIPT};
use crate::repositories::{REVIEW_RULES, SETUP_SCRIPT, TEARDOWN_SCRIPT};

/// The most of a file of instructions that is read.
const INSTRUCTIONS_BYTES: usize = 256 << 10;

/// The most tags that are looked at, the last ones.
const TAGS: usize = 1000;

/// How many names git is asked about at once: a project can have thousands
/// of private files, and a command has a longest length.
const AT_ONCE: usize = 500;

pub(super) const AGENTS: &str = "AGENTS.md";
pub(super) const CLAUDE: &str = "CLAUDE.md";
/// The other place Claude Code reads its instructions from.
const CLAUDE_ASIDE: &str = ".claude/CLAUDE.md";

/// How the names of the files that say what others may do start.
const LICENCES: [&str; 4] = ["license", "licence", "copying", "unlicense"];

/// The rules of the programs that look for passwords, where they are usual.
const SCAN_RULES: [&str; 4] = [
    ".betterleaks.toml",
    ".gitleaks.toml",
    ".github/secret_scanning.yml",
    ".secrets.baseline",
];

/// Files that say where a project is going, whatever their capitals.
const PLANS: [&str; 4] = ["roadmap.md", "todo.md", "docs/roadmap.md", "docs/todo.md"];

/// A list of what a project uses, at the top of its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Uses {
    Cargo,
    Pnpm,
    Npm,
    Yarn,
    Python,
}

impl Uses {
    pub(super) const ALL: [(Self, &'static str); 7] = [
        (Self::Cargo, "Cargo.lock"),
        (Self::Pnpm, "pnpm-lock.yaml"),
        (Self::Npm, "package-lock.json"),
        (Self::Yarn, "yarn.lock"),
        (Self::Python, "uv.lock"),
        (Self::Python, "poetry.lock"),
        (Self::Python, "requirements.txt"),
    ];
}

/// Folders that are generated wherever a file of this name is.
const GENERATED: [(&str, &str); 7] = [
    ("Cargo.toml", "target"),
    ("package.json", "node_modules"),
    ("pyproject.toml", "__pycache__"),
    ("requirements.txt", "__pycache__"),
    (".envrc", ".direnv"),
    ("build.gradle", ".gradle"),
    ("build.gradle.kts", ".gradle"),
];

/// What git is told of the folders and files that are not to be kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Generated {
    /// Folders that are generated, and files that hold what is private, that
    /// the project has or will have.
    pub(super) expected: Vec<String>,
    /// Those that would be kept if somebody did not look.
    pub(super) let_in: Vec<String>,
    /// Those that only a rule of this user, or of this computer, leaves out:
    /// others would keep them.
    pub(super) for_you_only: Vec<String>,
    /// Those that are kept.
    pub(super) kept: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LastVersion {
    pub(super) name: String,
    /// How many commits there are that it has not.
    pub(super) since: u64,
    /// It is not on what the main working tree has, and nothing else that is
    /// a version is.
    pub(super) is_elsewhere: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Written {
    pub(super) count: usize,
    /// What is to be corrected, with the name of the topic.
    pub(super) problems: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Facts {
    pub(super) branch: String,
    /// The last commit of the branch; empty when there is none.
    pub(super) head: String,
    /// How many commits there are; `None` when git could not tell.
    pub(super) commits: Option<u64>,
    /// The remotes, with all that a push to each goes to.
    pub(super) remotes: Option<Vec<Remote>>,
    /// The names of those that have something of this project, as far as git
    /// knows here.
    pub(super) sent_to: Vec<String>,
    /// What runs on this computer before a push is sent; `Some(None)` when
    /// nothing does.
    pub(super) push_hook: Option<Option<String>>,
    pub(super) licence: Found<String>,
    pub(super) readme: Found<String>,
    pub(super) ignore_file: bool,
    pub(super) generated: Option<Generated>,
    pub(super) uses: Vec<(Uses, &'static str)>,
    /// It says how cargo runs here, up to which programs it starts.
    pub(super) steers_cargo: bool,
    /// What was found in what it uses, if that was looked at.
    pub(super) audited: Option<(SetupState, String)>,
    /// `Ok(None)` when there is none.
    pub(super) version: Option<Option<LastVersion>>,
    /// A version that is further than the last one, and on another branch.
    pub(super) further: Option<String>,
    /// Which of the files that are changed from here are committed.
    pub(super) committed: Vec<String>,
    pub(super) agents: Found<String>,
    pub(super) claude: Found<String>,
    /// Where the instructions of Claude Code are.
    pub(super) claude_at: &'static str,
    /// Both names lead to one file.
    pub(super) one_file: bool,
    pub(super) setup: Found<bool>,
    pub(super) teardown: Found<bool>,
    /// The project describes its environment, which is loaded by itself.
    pub(super) describes_environment: bool,
    /// Private files that only the main working tree has.
    pub(super) only_here: Vec<String>,
    /// What it uses has to be installed in each folder.
    pub(super) installs: bool,
    pub(super) check: Found<bool>,
    /// What the forge runs.
    pub(super) workflows: Vec<String>,
    pub(super) review: Found<bool>,
    pub(super) areas: Found<bool>,
    pub(super) pictures: Found<bool>,
    pub(super) drawn_from: Found<bool>,
    pub(super) topics: Result<Written, String>,
    pub(super) plan: Option<String>,
    pub(super) scan_rules: Found<String>,
    pub(super) scans: Scans,
    /// What there is outside of the project for the lines it has nothing
    /// for.
    pub(super) own: HashMap<&'static str, Own>,
    /// The branches of the other worktrees, with the names of these.
    pub(super) worktrees: Vec<(String, String)>,
    /// The lines that the user said are not for this project.
    pub(super) skipped: BTreeSet<String>,
}

/// What git told, or nothing: that it could not is in the log, and the line
/// says that it is not known.
fn told<T>(what: &str, answer: Result<T, GitError>) -> Option<T> {
    answer
        .inspect_err(|error| log::warn!("{what} cannot be told: {}", Report(error)))
        .ok()
}

/// The computer an address leads to, without what goes before it: a name, or
/// a password. `None` for a folder of this computer.
pub(super) fn host(address: &str) -> Option<String> {
    let rest = match address.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split('/').next()?,
        // As `git` reads it: `host:path`, unless there is a slash before.
        None => {
            let (host, _) = address.split_once(':')?;
            if host.contains('/') {
                return None;
            }
            host
        }
    };
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let host = host.split(':').next().unwrap_or(host);
    (!host.is_empty()).then(|| host.to_owned())
}

/// Where an address leads to, to be told: the computer and the repository
/// there, or a folder. What goes before the computer, or after a `?`, can be
/// a password.
pub(super) fn place(address: &str) -> String {
    let Some(host) = host(address) else {
        let folder = address.strip_prefix("file://").unwrap_or(address);
        return format!("the folder {}", shown(folder));
    };
    let path = match address.split_once("://") {
        Some((_, rest)) => rest.split_once('/'),
        None => address.split_once(':'),
    };
    let path = path.map_or("", |(_, path)| path);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    match path {
        "" => shown(&host),
        path => shown(&format!("{host}/{path}")),
    }
}

/// Whether a file of this name holds what is private to one computer, as
/// `.env` and `.env.local` do, and not an example of it.
fn is_private(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(".env") else {
        return false;
    };
    let examples = ["example", "sample", "template", "dist", "defaults"];
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_".contains(&byte);
    // One of an unusual name is not written in rules, where it could mean
    // something else.
    rest.is_empty()
        || rest.starts_with('.')
            && rest.bytes().all(is_plain)
            && !examples.iter().any(|it| rest.contains(it))
}

impl Facts {
    /// Whether a line has something on this computer only, which is used as
    /// the project has nothing for it.
    pub(super) fn is_kept_here(&self, key: &str) -> bool {
        self.own.get(key).is_some_and(|own| !own.kept.is_empty())
    }

    /// What is said of what runs before something is sent, after what
    /// leaves; empty when nothing does.
    pub(super) fn before_a_push(&self) -> String {
        match &self.push_hook {
            Some(None) => String::new(),
            Some(Some(hook)) => format!(
                " Before it goes, the pre-push hook that is set up here runs on this computer, \
                 {}: it can hold it back, or send more by itself.",
                shown(hook)
            ),
            None => " Whether something of this computer runs before it goes is not known.".into(),
        }
    }

    /// The worktree on a branch of this name, or of this name and a number,
    /// as is given to a second one.
    pub(super) fn worktree_for(&self, branch: &str) -> Option<String> {
        let is_it = |other: &str| {
            other.strip_prefix(branch).is_some_and(|rest| {
                let number = rest.strip_prefix('-');
                rest.is_empty() || number.is_some_and(|number| number.parse::<u32>().is_ok())
            })
        };
        let found = self.worktrees.iter().find(|(other, _)| is_it(other));
        found.map(|(_, name)| name.clone())
    }

    pub(super) fn of(git: &dyn Git, main: &Worktree, audits: &Audits) -> std::io::Result<Self> {
        let root = Root::new(&main.path)?;
        let at = main.path.as_path();
        // Git writes zeros for a branch that has no commit yet.
        let head = Some(main.head.as_str()).filter(|head| head.bytes().any(|digit| digit != b'0'));
        let commits = match head {
            Some(head) => told("how many commits there are", git.count_commits(at, head)),
            None => Some(0),
        };
        let remotes = told("the remotes", git.remotes(at));
        let has_some = |remote: &&Remote| {
            let count = head.map(|head| git.unpublished(at, head, &remote.name));
            let missing = count.and_then(|count| told("what a copy has", count));
            missing.is_some_and(|missing| commits.is_some_and(|commits| missing < commits))
        };
        let sent_to = remotes.iter().flatten().filter(has_some);
        let sent_to = sent_to.map(|remote| remote.name.clone()).collect();
        let committed = head.map(|commit| Committed { git, at, commit }.names(""));
        let mut committed = match committed {
            Some(Found::There(names)) => names,
            _ => Vec::new(),
        };
        committed.retain(|name| [AGENTS, CLAUDE, ".gitignore"].contains(&name.as_str()));
        let (version, further) = last_version(git, main, head);

        let top = root.names("");
        let names: &[String] = top.there().map_or(&[], Vec::as_slice);
        // What is not in a folder that could not be read is not known.
        let one_of = |is_it: &dyn Fn(&str) -> bool| match &top {
            Found::There(names) => first(
                &root,
                names.iter().map(String::as_str).filter(|name| is_it(name)),
            ),
            Found::NotThere => Found::NotThere,
            Found::CannotTell(why) => Found::CannotTell(format!("the project {why}")),
        };
        let licence = one_of(&|name| {
            let name = name.to_ascii_lowercase();
            LICENCES.iter().any(|start| name.starts_with(start))
        });
        let readme = one_of(&|name| README_NAMES.contains(&name.to_ascii_lowercase().as_str()));

        let private: Vec<String> = (names.iter())
            .filter(|name| is_private(name))
            .cloned()
            .collect();
        let generated = generated(git, main, head, &root, &private);
        let kept = |name: &String| {
            let generated = generated.as_ref();
            generated.is_none_or(|generated| generated.kept.contains(name))
        };
        let only_here = private.iter().filter(|name| !kept(name)).cloned().collect();

        let aside = root.file(CLAUDE) == Found::NotThere && root.file(CLAUDE_ASIDE).is_there();
        let claude_at = if aside { CLAUDE_ASIDE } else { CLAUDE };
        let workflows = root.names(".github/workflows");
        let mut workflows = workflows.there().cloned().unwrap_or_default();
        workflows.retain(|name| {
            let end = name.rsplit_once('.').map(|(_, end)| end);
            matches!(end, Some("yml" | "yaml"))
        });
        let scans = Scans::of(&root, &workflows);
        let plan = PLANS.iter().find_map(|plan| {
            let (folder, wanted) = plan.rsplit_once('/').unwrap_or(("", plan));
            let names = root.names(folder);
            let mut names = names.there()?.iter();
            let name = names.find(|name| name.to_ascii_lowercase() == wanted)?;
            Some(match folder {
                "" => name.clone(),
                folder => format!("{folder}/{name}"),
            })
        });
        let uses = Uses::ALL.into_iter();
        let uses: Vec<_> = uses
            .filter(|(_, list)| root.file(list).is_there())
            .collect();
        Ok(Self {
            branch: main.branch.clone().unwrap_or_default(),
            head: head.unwrap_or_default().to_owned(),
            commits,
            remotes,
            sent_to,
            push_hook: told("what runs before a push", git.push_hook(at)),
            licence,
            readme,
            ignore_file: root.file(".gitignore").is_there(),
            steers_cargo: steers_cargo(&root),
            audited: audits.of(at, &root, &uses),
            uses,
            version,
            further,
            committed,
            agents: root.text(AGENTS, INSTRUCTIONS_BYTES),
            claude: root.text(claude_at, INSTRUCTIONS_BYTES),
            claude_at,
            one_file: root.is_one_file(AGENTS, claude_at),
            setup: root.file(SETUP_SCRIPT),
            teardown: root.file(TEARDOWN_SCRIPT),
            describes_environment: root.file(".envrc").is_there(),
            only_here,
            installs: root.file("package.json").is_there(),
            check: root.file(CHECK_SCRIPT),
            workflows,
            review: root.file(REVIEW_RULES),
            areas: root.file(AREAS_FILE),
            pictures: root.file(PICTURES_SCRIPT),
            drawn_from: root.file(DRAWN_FROM),
            topics: topics(main, &root),
            plan,
            scan_rules: first(&root, SCAN_RULES),
            scans,
            own: HashMap::new(),
            worktrees: Vec::new(),
            skipped: BTreeSet::new(),
            generated,
        })
    }
}

/// Whether the project has a say in which programs cargo starts. What cannot
/// be read could.
fn steers_cargo(root: &Root) -> bool {
    let says = [
        ".cargo/config",
        ".cargo/config.toml",
        "rust-toolchain",
        "rust-toolchain.toml",
    ];
    says.iter().any(|name| root.file(name) != Found::NotThere)
}

/// What git is told of what is generated and of what is private. `None` when
/// it could not be asked.
fn generated(
    git: &dyn Git,
    main: &Worktree,
    head: Option<&str>,
    root: &Root,
    private: &[String],
) -> Option<Generated> {
    let mut expected: Vec<String> = Vec::new();
    for (from, folder) in GENERATED {
        if root.file(from).is_there() && !expected.iter().any(|known| known == folder) {
            expected.push(folder.to_owned());
        }
    }
    let folders = expected.len();
    expected.extend(private.iter().cloned());
    // A rule can be about folders only: what is asked is something in it,
    // which does not have to exist.
    let within = |(at, name): (usize, &String)| match at < folders {
        true => format!("{name}/x"),
        false => name.clone(),
    };
    let asked: Vec<String> = expected.iter().enumerate().map(within).collect();
    let paths: Vec<&str> = asked.iter().map(String::as_str).collect();
    // By path, with whether the rule is of the project.
    let mut ignored: HashMap<String, bool> = HashMap::new();
    for paths in paths.chunks(AT_ONCE) {
        let some = told("what is ignored", git.ignored(&main.path, paths))?;
        ignored.extend(some.into_iter().map(|it| (it.path, it.by_the_project)));
    }
    let names: Vec<&str> = expected.iter().map(String::as_str).collect();
    let mut kept: Vec<String> = Vec::new();
    for names in names.chunks(AT_ONCE) {
        if let Some(head) = head {
            let entries = git.entries(&main.path, head, names);
            let entries = told("which files are kept", entries)?;
            kept.extend(entries.into_iter().map(|(path, _)| path));
        }
    }
    let is_kept: BTreeSet<&String> = kept.iter().collect();
    let of = |wanted: Option<bool>| -> Vec<String> {
        let all = expected.iter().zip(&asked);
        all.filter(|(_, asked)| ignored.get(*asked).copied() == wanted)
            .filter(|(name, _)| !is_kept.contains(name))
            .map(|(name, _)| name.clone())
            .collect()
    };
    let (let_in, for_you_only) = (of(None), of(Some(false)));
    Some(Generated {
        expected,
        let_in,
        for_you_only,
        kept,
    })
}

/// The last version, and one that is further on another branch.
fn last_version(
    git: &dyn Git,
    main: &Worktree,
    head: Option<&str>,
) -> (Option<Option<LastVersion>>, Option<String>) {
    let Some(head) = head else {
        return (Some(None), None);
    };
    let tags_of = |commit| told("the tags", git.tags(&main.path, commit, TAGS));
    let (Some(here), Some(all)) = (tags_of(Some(head)), tags_of(None)) else {
        return (None, None);
    };
    let (last_here, last_of_all) = (versions::last(&here), versions::last(&all));
    let Some((tag, _)) = last_here.as_ref().or(last_of_all.as_ref()) else {
        return (Some(None), None);
    };
    let further = match (&last_here, &last_of_all) {
        (Some((_, here)), Some((tag, other)))
            if other.prefix == here.prefix && other.is_after(here) =>
        {
            Some(tag.name.clone())
        }
        _ => None,
    };
    let from = format!("refs/tags/{}", tag.name);
    let since = git.commits_missing_from(&main.path, &from, head);
    let since = told("how many commits came after a version", since);
    let last = since.map(|since| {
        Some(LastVersion {
            name: tag.name.clone(),
            since,
            is_elsewhere: last_here.is_none(),
        })
    });
    (last, further)
}

fn topics(main: &Worktree, root: &Root) -> Result<Written, String> {
    let entries = Topics::of(&main.path)
        .list()
        .map_err(|error| error.to_string())?;
    let mut problems = Vec::new();
    for entry in &entries {
        match &entry.topic {
            Ok(topic) => {
                let theirs = topic.problems().iter();
                problems.extend(theirs.map(|problem| format!("{}: {problem}", entry.name)));
                let documents = topic.decisions().iter();
                let documents = documents.filter_map(|decision| decision.document.as_deref());
                let gone = documents.filter(|document| root.file(document) == Found::NotThere);
                problems.extend(gone.map(|document| {
                    format!("{}: the document {document} is not there", entry.name)
                }));
            }
            Err(error) => problems.push(format!("{}: {error}", entry.name)),
        }
    }
    let between = roadmap::problems(&entries).into_iter();
    problems.extend(between.map(|(name, problem)| format!("{name}: {problem}")));
    Ok(Written {
        count: entries.len(),
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_told_without_what_is_private_in_it() {
        for (address, expected) in [
            ("git@github.com:a/b.git", Some("github.com")),
            (
                "https://someone:secret@host.example/a",
                Some("host.example"),
            ),
            ("ssh://git@host.example:2222/a/b", Some("host.example")),
            ("https://host.example", Some("host.example")),
            ("/srv/copies/a.git", None),
            ("../a.git", None),
            ("./a:b", None),
            ("file:///srv/a.git", None),
        ] {
            assert_eq!(host(address).as_deref(), expected, "{address}");
        }
        for (address, expected) in [
            ("git@github.com:a/b.git", "github.com/a/b"),
            (
                "https://me:secret@host.example/a/b.git?token=c",
                "host.example/a/b",
            ),
            ("ssh://git@host.example:2222/a/b/", "host.example/a/b"),
            ("https://host.example", "host.example"),
            ("/srv/copies/a.git", "the folder /srv/copies/a.git"),
            ("file:///srv/a b", "the folder \u{201c}/srv/a b\u{201d}"),
        ] {
            assert_eq!(place(address), expected, "{address}");
        }
    }

    #[test]
    fn an_example_is_not_private() {
        for name in [".env", ".env.local", ".env.production"] {
            assert!(is_private(name), "{name}");
        }
        for name in [".envrc", ".env.example", ".environment", "env", ".env.*"] {
            assert!(!is_private(name), "{name}");
        }
    }
}
