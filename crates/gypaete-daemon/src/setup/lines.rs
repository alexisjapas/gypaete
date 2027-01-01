//! What the page of a project says of each thing that can be set up. This is
//! the one place where the state of a line is decided, from what
//! [`Facts`] found: what cannot be known is said to be unknown, and never to
//! be missing.
//!
//! The words are for a person who does not program; what those who do call
//! it comes beside.

use gypaete_proto::{SetupLine, SetupState as State};

use gypaete_git::Remote;

use super::facts::{AGENTS, Facts, LastVersion, host};
use super::look::Found;
use super::scans::Told;
use super::shown::{cleaned, shown};

/// What tells the lines from each other, in their order. They are kept on the
/// disk: one that is there keeps its name.
pub(super) const KEYS: [&str; 18] = [
    "git",
    "online",
    "licence",
    "readme",
    "ignored",
    "dependencies",
    "versions",
    "instructions",
    "shared-instructions",
    "topics",
    "topics-mistakes",
    "prepare",
    "check",
    "review",
    "areas",
    "pictures",
    "scan",
    "history",
];

const PROJECT: &str = "The project";
const AGENTS_GROUP: &str = "Its agents";
const SIDE_BY_SIDE: &str = "Work side by side";
const SECRETS: &str = "Passwords and keys";

/// The most mistakes that are named.
const NAMED: usize = 3;

/// The most names that are said one after the other.
const MOST_NAMES: usize = 6;

/// The most characters of what is said to be found. Names and mistakes come
/// from the repository, and can be as long as one likes.
const FOUND: usize = 600;

type Says = (State, String);

/// A line that says nothing yet of the project.
fn line(
    key: &str,
    group: &str,
    title: &str,
    technical: &str,
    says: Says,
    brings: &str,
    implies: &[&str],
) -> SetupLine {
    SetupLine {
        key: key.to_owned(),
        group: group.to_owned(),
        title: title.to_owned(),
        technical: technical.to_owned(),
        state: says.0,
        found: says.1,
        brings: brings.to_owned(),
        implies: implies.iter().map(|&words| words.to_owned()).collect(),
        needs: String::new(),
        skipped: false,
        agent: None,
        direct: None,
        under_way: String::new(),
        places: Vec::new(),
    }
}

pub(super) fn things(count: u64, one: &str, several: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { several })
}

/// Names of the project one after the other, as they are shown.
fn named_as_shown(names: &[String]) -> String {
    // No more than those that are said: there can be thousands.
    let some = names.iter().take(MOST_NAMES).map(|name| shown(name));
    let some: Vec<String> = some.collect();
    match names.len().saturating_sub(MOST_NAMES) {
        0 => named(&some),
        more => format!("{} and {more} more", some.join(", ")),
    }
}

/// Names one after the other: `a, b and c`, and how many more there are.
pub(super) fn named(names: &[String]) -> String {
    if names.len() > MOST_NAMES {
        let more = names.len() - MOST_NAMES;
        return format!("{} and {more} more", names[..MOST_NAMES].join(", "));
    }
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [others @ .., last] => format!("{} and {last}", others.join(", ")),
    }
}

fn is_or_are(count: usize) -> &'static str {
    if count == 1 { "is" } else { "are" }
}

fn not_known(why: &str) -> Says {
    (State::Unknown, format!("Not known: {why}"))
}

/// What there is to say of all lines, in the order of [`KEYS`].
pub(super) fn lines(facts: &Facts) -> Vec<SetupLine> {
    let mut lines = Vec::from(the_project(facts));
    lines.extend(its_agents(facts));
    lines.extend(side_by_side(facts));
    lines.extend(secrets(facts));
    for line in &mut lines {
        line.found = cleaned(&line.found, FOUND);
    }
    lines
}

// --------------------------------------------------------------- The project

fn the_project(facts: &Facts) -> [SetupLine; 7] {
    let mut git = line(
        "git",
        PROJECT,
        "Its history is kept",
        "git",
        history_kept(facts),
        "Each change is kept with why it was made, and can be looked at again or taken back. \
         Agents work side by side on it.",
        &["What was once committed stays in the history, also when it is deleted later."],
    );
    if git.state == State::Missing {
        git.needs = "Commit the first files, in a terminal or by asking an agent there: a \
                     worktree starts from a commit."
            .to_owned();
    }
    let mut copy = line(
        "online",
        PROJECT,
        "A copy online",
        "git remote",
        online(facts),
        "The project outlives this computer, and can be reached from another one.",
        &[
            "What is committed leaves this computer, all of the history with it.",
            "Whoever can see the copy sees all of that. A private one is seen by you alone, and \
             by whom you let in.",
        ],
    );
    let mut all = facts.remotes.iter().flatten();
    if copy.state == State::Missing
        && let Some(remote) = all.next()
    {
        copy.needs = format!(
            "\u{201c}git remote set-url {}\u{201d} with an address after it, typed in a terminal, \
             gives it one.",
            shown(&remote.name)
        );
    }
    let away = facts.remotes.iter().flatten().find(|it| is_away(it));
    if let Some(remote) = away.filter(|_| copy.state == State::Unknown && facts.commits != Some(0))
    {
        copy.needs = format!(
            "\u{201c}git push -u {} HEAD\u{201d}, typed in a terminal, sends the branch you are \
             on.",
            shown(&remote.name)
        );
    }
    [
        git,
        copy,
        line(
            "licence",
            PROJECT,
            "What others may do with it",
            "LICENSE",
            licence(facts),
            "Those who see the project know whether they may use it, change it and share it. \
             Without one, they may not.",
            &["One file. What was given to others under it cannot be taken back."],
        ),
        line(
            "readme",
            PROJECT,
            "What it is, in a few words",
            "README",
            match &facts.readme {
                Found::There(name) => (State::InPlace, format!("{} says it", shown(name))),
                Found::NotThere => (State::Missing, "No file says it".to_owned()),
                Found::CannotTell(why) => not_known(why),
            },
            "Whoever comes to the project knows what it is and how to begin, you as well in a \
             year. It is shown on this page.",
            &["One file, to be kept up to date."],
        ),
        line(
            "ignored",
            PROJECT,
            "Generated files are left out",
            ".gitignore",
            ignored(facts),
            "What programs make by themselves, and what is private to this computer, is not \
             kept in the history by mistake: it stays small, and readable.",
            &["A few lines in one file. Nothing is deleted from the disk."],
        ),
        line(
            "dependencies",
            PROJECT,
            "No known faults in what it uses",
            "dependency audit",
            dependencies(facts),
            "A project is built on the work of others. When a hole is found in one of these \
             parts, it is good to know it before somebody uses it.",
            &[
                "The names and versions of the parts are compared with a public list, over the \
               network. No file of the project is sent.",
            ],
        ),
        line(
            "versions",
            PROJECT,
            "Versions are marked",
            "git tags",
            version(facts),
            "A version is a moment one can name, go back to and give to others: \u{201c}it \
             worked in v0.3.0\u{201d}.",
            &[
                "A mark in the history, on this computer until it is put online.",
                "Once online, it can start what the project publishes by itself.",
            ],
        ),
    ]
}

fn history_kept(facts: &Facts) -> Says {
    match facts.commits {
        None => not_known("git could not count the commits"),
        Some(0) => (
            State::Missing,
            "Git is there, and nothing is committed yet".to_owned(),
        ),
        Some(count) => {
            let commits = things(count, "commit", "commits");
            let on = match facts.branch.as_str() {
                "" => String::new(),
                branch => format!(" on {}", shown(branch)),
            };
            (State::InPlace, format!("{commits}{on}"))
        }
    }
}

fn online(facts: &Facts) -> Says {
    let Some(remotes) = &facts.remotes else {
        return not_known("git could not say where its copies are");
    };
    if remotes.is_empty() {
        let only = "It is only on this computer".to_owned();
        return (State::Missing, only);
    }
    if remotes.iter().all(|remote| remote.addresses.is_empty()) {
        let names: Vec<String> = remotes.iter().map(|it| it.name.clone()).collect();
        let has = if names.len() == 1 { "has" } else { "have" };
        return (
            State::Missing,
            format!("{} {has} no address", named_as_shown(&names)),
        );
    }
    let told = |wanted: bool| -> Vec<String> {
        let away = remotes.iter().filter(|remote| is_away(remote));
        let away = away.filter(|remote| facts.sent_to.contains(&remote.name) == wanted);
        away.map(|remote| {
            let mut hosts: Vec<String> = Vec::new();
            for host in remote.addresses.iter().filter_map(|it| host(it)) {
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
            format!("{} ({})", named_as_shown(&hosts), shown(&remote.name))
        })
        .collect()
    };
    let (sent, not_sent) = (told(true), told(false));
    // A version can have been: git writes down where the branches are.
    let nothing = "nothing shows that a branch of it was ever sent to";
    match (sent.as_slice(), not_sent.as_slice()) {
        // It can be a disk of the network, or be sent elsewhere from there.
        ([], []) => not_known("its copy is a folder, which can be on this very computer"),
        ([], places) => not_known(&format!("{nothing} {}", named(places))),
        (sent, []) => (State::InPlace, format!("On {}", named(sent))),
        (sent, places) => (
            State::InPlace,
            format!("On {}; {nothing} {}", named(sent), named(places)),
        ),
    }
}

/// Whether a copy is on another computer.
fn is_away(remote: &Remote) -> bool {
    remote.addresses.iter().any(|it| host(it).is_some())
}

fn licence(facts: &Facts) -> Says {
    let is_alone = facts.remotes.as_ref().is_some_and(Vec::is_empty);
    match &facts.licence {
        Found::There(name) => (State::InPlace, format!("{} says it", shown(name))),
        Found::CannotTell(why) => not_known(why),
        Found::NotThere if is_alone => (
            State::NothingToDo,
            "No file says it, and nobody else can see the project: it has no copy online"
                .to_owned(),
        ),
        // Whether it is public is known only where its copy is.
        Found::NotThere => (
            State::Unknown,
            "No file says it. It only matters if others can see the project, which is not known \
             from here"
                .to_owned(),
        ),
    }
}

fn ignored(facts: &Facts) -> Says {
    let Some(generated) = &facts.generated else {
        return not_known("git could not say what is left out");
    };
    if !generated.kept.is_empty() {
        let kept = &generated.kept;
        let is = is_or_are(kept.len());
        return (
            State::ToCorrect,
            format!(
                "{} {is} kept in the history, and should not be",
                named_as_shown(kept)
            ),
        );
    }
    if !generated.let_in.is_empty() {
        let let_in = &generated.let_in;
        return (
            State::Missing,
            format!("Nothing keeps {} out", named_as_shown(let_in)),
        );
    }
    if !generated.for_you_only.is_empty() {
        let yours = &generated.for_you_only;
        return (
            State::Missing,
            format!(
                "Only your own rules, on this computer, keep {} out: the project has none for it",
                named_as_shown(yours)
            ),
        );
    }
    if !generated.expected.is_empty() {
        let expected = &generated.expected;
        let is = is_or_are(expected.len());
        return (
            State::InPlace,
            format!("{} {is} left out", named_as_shown(expected)),
        );
    }
    let file = if facts.ignore_file {
        "There are rules for it, and Gypaete does not know what this project makes"
    } else {
        "Gypaete does not know what this project makes"
    };
    (State::Unknown, file.to_owned())
}

fn dependencies(facts: &Facts) -> Says {
    if let Some(found) = &facts.audited {
        return found.clone();
    }
    let lists: Vec<String> = (facts.uses.iter())
        .map(|(_, list)| (*list).to_owned())
        .collect();
    if lists.is_empty() {
        let none = "No list of what it uses is at the top of the project";
        return (State::Unknown, none.to_owned());
    }
    (
        State::Unknown,
        format!("{} says what it uses, and was not looked at", named(&lists)),
    )
}

fn version(facts: &Facts) -> Says {
    match &facts.version {
        None => not_known("git could not list the tags"),
        Some(Some(last)) if last.is_elsewhere => (
            State::InPlace,
            format!(
                "{} is the last one, on another branch: none is marked on this one",
                last.name
            ),
        ),
        Some(Some(LastVersion { name, since, .. })) => {
            let since = match since {
                0 => "nothing came after it".to_owned(),
                _ => format!("{} since", things(*since, "commit", "commits")),
            };
            let further = match &facts.further {
                Some(further) => format!("; {further} is on another branch"),
                None => String::new(),
            };
            let found = format!("{name} is the last one, {since}{further}");
            (State::InPlace, found)
        }
        Some(None) if facts.commits == Some(0) => (
            State::NothingToDo,
            "There is nothing to mark yet".to_owned(),
        ),
        // Another computer can have marked some that were not fetched.
        Some(None) if facts.remotes.as_ref().is_none_or(|all| !all.is_empty()) => (
            State::Missing,
            "None is marked, as far as this computer knows".to_owned(),
        ),
        Some(None) => (State::Missing, "None is marked yet".to_owned()),
    }
}

// ---------------------------------------------------------------- Its agents

fn its_agents(facts: &Facts) -> [SetupLine; 4] {
    [
        line(
            "instructions",
            AGENTS_GROUP,
            "Agents know how to work here",
            "AGENTS.md, CLAUDE.md",
            instructions(facts),
            "An agent begins with what matters here: where things are, how to try them, what \
             not to do. You do not have to say it again each time.",
            &["One file that each agent reads as it starts, so a short one is better."],
        ),
        line(
            "shared-instructions",
            AGENTS_GROUP,
            "All agents are told the same",
            "AGENTS.md and CLAUDE.md",
            shared(facts),
            "Claude Code reads CLAUDE.md, and most others AGENTS.md. With one that leads to the \
             other, whichever agent you start knows the same.",
            &["The text is in AGENTS.md, and CLAUDE.md is one line that leads there."],
        ),
        line(
            "topics",
            AGENTS_GROUP,
            "What is worked on is written down",
            ".gypaete/topics",
            topics(facts),
            "This page shows where the project stands, what can start and what waits for \
             something else, and an agent can be started on a topic.",
            &[
                "A small file for each topic, which agents keep up to date as they work.",
                "They are as public as the project.",
            ],
        ),
        line(
            "topics-mistakes",
            AGENTS_GROUP,
            "The topics can all be read",
            "gypaete topic check",
            mistakes(facts),
            "What this page shows of the topics is right.",
            &["Only the files of the topics change."],
        ),
    ]
}

fn instructions(facts: &Facts) -> Says {
    let files = [(AGENTS, &facts.agents), (facts.claude_at, &facts.claude)];
    let (mut there, mut why) = (Vec::new(), None);
    let mut are_empty = false;
    for (name, found) in files {
        match found {
            Found::There(text) if text.trim().is_empty() => are_empty = true,
            Found::There(_) => there.push(name.to_owned()),
            Found::NotThere => {}
            Found::CannotTell(reason) => why = Some(format!("{name} {reason}")),
        }
    }
    if !there.is_empty() {
        let says = if there.len() == 1 { "says" } else { "say" };
        return (State::InPlace, format!("{} {says} it", named(&there)));
    }
    match why {
        Some(why) => not_known(&why),
        None if are_empty => (State::Missing, "The file for it is empty".to_owned()),
        None => (State::Missing, "No file says it".to_owned()),
    }
}

/// Whether a text takes in another file of instructions, as Claude Code
/// reads them: `@` and its path.
fn takes_in(text: &str, name: &str) -> bool {
    text.split_whitespace().any(|word| {
        let path = word.strip_prefix('@');
        path.is_some_and(|path| path.trim_start_matches("./").trim_start_matches("../") == name)
    })
}

fn shared(facts: &Facts) -> Says {
    let claude_at = facts.claude_at;
    match (&facts.agents, &facts.claude) {
        (Found::There(_), Found::There(_)) if facts.one_file => (
            State::InPlace,
            format!("{AGENTS} and {claude_at} are one file"),
        ),
        (Found::There(_), Found::There(claude)) if takes_in(claude, AGENTS) => {
            (State::InPlace, format!("{claude_at} leads to {AGENTS}"))
        }
        (Found::There(agents), Found::There(claude)) if agents == claude => (
            State::InPlace,
            format!("{AGENTS} and {claude_at} say the same, for now"),
        ),
        (Found::There(_), Found::There(_)) => (
            State::Unknown,
            format!("There are {AGENTS} and {claude_at}, and nothing says that they agree"),
        ),
        (Found::CannotTell(why), _) => not_known(&format!("{AGENTS} {why}")),
        (_, Found::CannotTell(why)) => not_known(&format!("{claude_at} {why}")),
        (Found::There(_), Found::NotThere) => (
            State::Missing,
            format!("Only {AGENTS} is there, which Claude Code does not look for"),
        ),
        (Found::NotThere, Found::There(_)) => (
            State::Missing,
            format!("Only {claude_at} is there, which other agents do not look for"),
        ),
        (Found::NotThere, Found::NotThere) => (
            State::NothingToDo,
            "Agents are told nothing here yet".to_owned(),
        ),
    }
}

fn topics(facts: &Facts) -> Says {
    match &facts.topics {
        Err(why) => not_known(why),
        Ok(written) if written.count > 0 => (
            State::InPlace,
            things(written.count as u64, "topic", "topics"),
        ),
        Ok(_) => {
            let from = match &facts.plan {
                Some(plan) => format!(". {plan} says where the project is going"),
                None => String::new(),
            };
            (State::Missing, format!("No topic is written{from}"))
        }
    }
}

fn mistakes(facts: &Facts) -> Says {
    match &facts.topics {
        Err(why) => not_known(why),
        Ok(written) if written.count == 0 => {
            (State::NothingToDo, "There is no topic to read".to_owned())
        }
        Ok(written) if written.problems.is_empty() => {
            (State::InPlace, "Nothing is to be corrected".to_owned())
        }
        Ok(written) => {
            let problems = &written.problems;
            let first = problems[..problems.len().min(NAMED)].join("; ");
            let more = match problems.len().saturating_sub(NAMED) {
                0 => String::new(),
                more => format!("; and {more} more"),
            };
            (State::ToCorrect, format!("{first}{more}"))
        }
    }
}

// --------------------------------------------------------- Work side by side

fn side_by_side(facts: &Facts) -> [SetupLine; 5] {
    [
        line(
            "prepare",
            SIDE_BY_SIDE,
            "A new worktree is ready to work in",
            ".gypaete/setup",
            prepare(facts),
            "A worktree has only what is committed. What is missing, such as a private file or \
             what has to be installed, is put there before its agent starts.",
            &["It runs in the terminal of each new worktree, whose agent starts after it."],
        ),
        line(
            "check",
            SIDE_BY_SIDE,
            "Work is tried before it is merged",
            ".gypaete/check",
            kept_here(facts, "check").unwrap_or_else(|| {
                script(&facts.check, ".gypaete/check", "runs", || {
                    let online = match facts.workflows.as_slice() {
                        [] => String::new(),
                        files => format!(
                            ". What runs online ({}) is not run here",
                            named_as_shown(files)
                        ),
                    };
                    format!("Nothing says how to try it{online}")
                })
            }),
            "Worktrees that work alone can fail together. They are put together apart and tried, \
             and the main branch moves only if all is well.",
            &[
                "It runs on this computer before each merge, for as long as the tests of the \
               project take.",
            ],
        ),
        line(
            "review",
            SIDE_BY_SIDE,
            "The second agent knows what matters",
            ".gypaete/review",
            kept_here(facts, "review").unwrap_or_else(|| {
                file(
                    &facts.review,
                    ".gypaete/review",
                    "The second agent is told nothing special",
                )
            }),
            "An agent that did not write the work reads it before you do. Here it can be told \
             what to look at the most in this project.",
            &["One short text, which the second agent reads each time."],
        ),
        line(
            "areas",
            SIDE_BY_SIDE,
            "The parts have names you know",
            ".gypaete/areas",
            kept_here(facts, "areas").unwrap_or_else(|| {
                file(
                    &facts.areas,
                    ".gypaete/areas",
                    "The names of the folders are shown instead",
                )
            }),
            "A review says \u{201c}touches the window, not the payments\u{201d} rather than the \
             names of folders.",
            &["One line for each part, to be changed when the folders are."],
        ),
        line(
            "pictures",
            SIDE_BY_SIDE,
            "What changes on the screen is shown",
            ".gypaete/pictures",
            pictures(facts),
            "A review shows what a change does to what one sees, before and after, side by side. \
             It is for a project that has something to look at.",
            &[
                "A script of the project draws them, which takes time and room on the disk for \
                 each worktree that is ready.",
            ],
        ),
    ]
}

/// What is said of a script that can be there.
fn script(found: &Found<bool>, name: &str, runs: &str, without: impl FnOnce() -> String) -> Says {
    match found {
        Found::There(true) => (State::InPlace, format!("{name} {runs}")),
        Found::There(false) => (
            State::ToCorrect,
            format!("{name} is there, and is not marked as a program: it cannot run"),
        ),
        Found::NotThere => (State::Missing, without()),
        Found::CannotTell(why) => not_known(&format!("{name} {why}")),
    }
}

fn file(found: &Found<bool>, name: &str, without: &str) -> Says {
    match found {
        Found::There(_) => (State::InPlace, format!("{name} says it")),
        Found::NotThere => (State::Missing, without.to_owned()),
        Found::CannotTell(why) => not_known(&format!("{name} {why}")),
    }
}

/// What is said of a line whose files are on this computer only.
fn kept_here(facts: &Facts, key: &str) -> Option<Says> {
    facts.is_kept_here(key).then(|| {
        (
            State::InPlace,
            "On this computer only: the project does not have it".to_owned(),
        )
    })
}

fn prepare(facts: &Facts) -> Says {
    if let Some(says) = kept_here(facts, "prepare") {
        return says;
    }
    let after = match facts.teardown {
        Found::There(true) => ", and .gypaete/teardown clears after it",
        _ => "",
    };
    if facts.setup != Found::NotThere {
        let runs = format!("runs in each new one{after}");
        return script(&facts.setup, ".gypaete/setup", &runs, String::new);
    }
    if !facts.only_here.is_empty() {
        let only = &facts.only_here;
        let is = is_or_are(only.len());
        return (
            State::Missing,
            format!(
                "{} {is} only in the main folder: a new worktree has to do without",
                named_as_shown(only)
            ),
        );
    }
    if facts.describes_environment {
        return (
            State::InPlace,
            format!("What .envrc describes is loaded in each new one{after}"),
        );
    }
    if facts.installs {
        let installs = "What package.json asks for has to be installed in each new one";
        return (State::Missing, installs.to_owned());
    }
    (
        State::Unknown,
        "Nothing is run, and nothing shows that something is missing there".to_owned(),
    )
}

fn pictures(facts: &Facts) -> Says {
    let name = ".gypaete/pictures";
    let drawn = script(&facts.pictures, name, "draws them", || {
        "Nothing draws them".to_owned()
    });
    match (&facts.drawn_from, drawn.0) {
        (Found::NotThere, State::InPlace) => (
            State::ToCorrect,
            format!(
                "{name} is there, without {name}-from, which says which files are drawn: nothing \
                 is drawn"
            ),
        ),
        (Found::CannotTell(why), State::InPlace) => not_known(&format!("{name}-from {why}")),
        _ => drawn,
    }
}

// -------------------------------------------------------- Passwords and keys

fn secrets(facts: &Facts) -> [SetupLine; 2] {
    let with = |mut line: SetupLine, told: Told| {
        (line.needs, line.places) = (told.needs, told.places);
        line
    };
    let new_ones = facts.scans.new_ones(&facts.scan_rules);
    let history = facts.scans.history(&facts.head, facts.commits);
    [
        with(
            line(
                "scan",
                SECRETS,
                "New ones do not get in",
                "secret scan of new commits",
                (new_ones.state, new_ones.found.clone()),
                "A password that is sent is in every copy, for good. It is seen before that, \
                 while it is still on this computer.",
                &[
                    "A look at what a merge or a push adds, when you ask for it here, on this \
                     computer. Nothing is sent, and nothing is prevented: you are told, and \
                     decide.",
                    "What is committed, merged or pushed in a terminal is not looked at.",
                ],
            ),
            new_ones,
        ),
        with(
            line(
                "history",
                SECRETS,
                "None got in before",
                "secret scan of the history",
                (history.state, history.found.clone()),
                "What was committed long ago is looked at once, before the project is shown to \
                 others.",
                &[
                    "A look at all that leads to the last commit of the main folder, on this \
                     computer. Nothing is sent. Other branches are not looked at.",
                    "What is found can be an example, and nothing found does not prove that \
                     nothing is there.",
                    "A password that is found has to be changed where it is used: to take it out \
                     of the history does not make it secret again.",
                ],
            ),
            history,
        ),
    ]
}

#[cfg(test)]
#[path = "lines/tests.rs"]
pub(super) mod tests;
