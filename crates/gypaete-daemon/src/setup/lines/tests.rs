use super::*;
use crate::setup::facts::{Generated, Uses, Written};
use crate::setup::requests;
use crate::setup::scans::Scans;

/// A project with a commit and nothing else, where all could be looked at.
pub(in crate::setup) fn bare() -> Facts {
    Facts {
        branch: "main".to_owned(),
        head: "a1".to_owned(),
        commits: Some(1),
        remotes: Some(Vec::new()),
        sent_to: Vec::new(),
        push_hook: Some(None),
        licence: Found::NotThere,
        readme: Found::NotThere,
        ignore_file: false,
        generated: Some(Generated::default()),
        uses: Vec::new(),
        steers_cargo: false,
        audited: None,
        version: Some(None),
        further: None,
        committed: Vec::new(),
        agents: Found::NotThere,
        claude: Found::NotThere,
        claude_at: "CLAUDE.md",
        one_file: false,
        setup: Found::NotThere,
        teardown: Found::NotThere,
        describes_environment: false,
        only_here: Vec::new(),
        installs: false,
        check: Found::NotThere,
        workflows: Vec::new(),
        review: Found::NotThere,
        areas: Found::NotThere,
        pictures: Found::NotThere,
        drawn_from: Found::NotThere,
        topics: Ok(Written {
            count: 0,
            problems: Vec::new(),
        }),
        plan: None,
        scan_rules: Found::NotThere,
        scans: Scans::default(),
        own: Default::default(),
        worktrees: Vec::new(),
        skipped: Default::default(),
    }
}

fn copy(name: &str, addresses: &[&str]) -> Remote {
    Remote {
        name: name.to_owned(),
        addresses: words(addresses),
    }
}

fn says(facts: &Facts, key: &str) -> (State, String) {
    let line = lines(facts).into_iter().find(|line| line.key == key);
    let line = line.expect("there is such a line");
    (line.state, line.found)
}

fn state(facts: &Facts, key: &str) -> State {
    says(facts, key).0
}

fn text(text: &str) -> Found<String> {
    Found::There(text.to_owned())
}

fn cannot<T>() -> Found<T> {
    Found::CannotTell("leads out of the project, and is not followed".to_owned())
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|&word| word.to_owned()).collect()
}

#[test]
fn there_is_a_line_for_each_key_and_each_says_what_it_is_for() {
    let lines = lines(&bare());
    let keys: Vec<&str> = lines.iter().map(|line| line.key.as_str()).collect();
    assert_eq!(keys, KEYS);
    for line in &lines {
        for words in [&line.title, &line.technical, &line.found, &line.brings] {
            assert!(!words.is_empty(), "{line:?}");
        }
        assert!(!line.implies.is_empty(), "{line:?}");
    }
    // The lines of a group follow each other.
    let mut groups: Vec<&str> = lines.iter().map(|line| line.group.as_str()).collect();
    groups.dedup();
    assert_eq!(groups, [PROJECT, AGENTS_GROUP, SIDE_BY_SIDE, SECRETS]);
}

#[test]
fn what_cannot_be_known_is_never_missing() {
    let unknown = Facts {
        commits: None,
        remotes: None,
        licence: cannot(),
        readme: cannot(),
        generated: None,
        version: None,
        agents: cannot(),
        claude: cannot(),
        setup: cannot(),
        check: cannot(),
        review: cannot(),
        areas: cannot(),
        pictures: cannot(),
        topics: Err("cannot read .gypaete/topics".to_owned()),
        ..bare()
    };
    for line in lines(&unknown) {
        let expected = match line.key.as_str() {
            // Nothing on this computer looks: that is known.
            "scan" => State::Missing,
            _ => State::Unknown,
        };
        assert_eq!(line.state, expected, "{line:?}");
    }
}

#[test]
fn a_project_without_a_commit_says_what_to_do_first() {
    let facts = Facts {
        commits: Some(0),
        ..bare()
    };
    let git = lines(&facts).remove(0);
    assert_eq!(git.state, State::Missing);
    assert!(git.needs.starts_with("Commit the first files"));
    assert_eq!(state(&facts, "versions"), State::NothingToDo);
    assert_eq!(lines(&bare())[0].needs, "");
}

#[test]
fn a_folder_is_not_said_to_be_online() {
    let at = |remotes: &[Remote], sent_to: &[&str]| {
        let facts = Facts {
            remotes: Some(remotes.to_vec()),
            sent_to: words(sent_to),
            ..bare()
        };
        (says(&facts, "online"), state(&facts, "licence"))
    };
    let (alone, licence) = at(&[], &[]);
    assert_eq!(alone.0, State::Missing);
    assert_eq!(licence, State::NothingToDo);
    let (folder, _) = at(&[copy("origin", &["/srv/a"])], &["origin"]);
    assert_eq!(folder.0, State::Unknown);
    let away = copy(
        "origin",
        &["git@github.com:a/b", "/srv/a", "https://c@d.example/b"],
    );
    let backup = copy("backup", &["/srv/a"]);
    let (both, licence) = at(&[backup, away.clone()], &["origin", "backup"]);
    let found = "On github.com and d.example (origin)".to_owned();
    assert_eq!(both, (State::InPlace, found));
    // Whether others see it is not known from here.
    assert_eq!(licence, State::Unknown);

    // An address is not a copy yet.
    let other = copy("other", &["git@host.example:a/b"]);
    let ((state, found), _) = at(std::slice::from_ref(&other), &[]);
    assert_eq!(state, State::Unknown);
    assert!(
        found.ends_with("ever sent to host.example (other)"),
        "{found}"
    );
    let ((state, found), _) = at(&[away, other], &["origin"]);
    assert_eq!(state, State::InPlace);
    assert!(
        found.contains("ever sent to host.example (other)"),
        "{found}"
    );
}

#[test]
fn what_is_kept_by_mistake_comes_before_what_could_be() {
    let with = |expected: &[&str], let_in: &[&str], kept: &[&str]| {
        let facts = Facts {
            generated: Some(Generated {
                expected: words(expected),
                let_in: words(let_in),
                kept: words(kept),
                for_you_only: Vec::new(),
            }),
            ..bare()
        };
        says(&facts, "ignored")
    };
    assert_eq!(with(&[], &[], &[]).0, State::Unknown);
    assert_eq!(
        with(&["target"], &[], &[]),
        (State::InPlace, "target is left out".to_owned())
    );
    assert_eq!(
        with(&["target", ".env"], &["target", ".env"], &[]),
        (
            State::Missing,
            "Nothing keeps target and .env out".to_owned()
        )
    );
    let (state, found) = with(&["target", ".env"], &["target"], &[".env"]);
    assert_eq!(state, State::ToCorrect);
    assert!(found.starts_with(".env is kept in the history"), "{found}");
}

#[test]
fn the_usual_files_are_as_good_as_those_of_gypaete() {
    let facts = Facts {
        claude: text("Be kind."),
        describes_environment: true,
        scan_rules: text(".gitleaks.toml"),
        ..bare()
    };
    for key in ["instructions", "prepare"] {
        assert_eq!(state(&facts, key), State::InPlace, "{key}");
    }
    // Rules do not say that something follows them.
    let (scan, found) = says(&facts, "scan");
    assert_eq!(scan, State::Unknown);
    assert!(found.contains(".gitleaks.toml"), "{found}");
    assert_eq!(state(&facts, "history"), State::Unknown);
}

#[test]
fn instructions_are_shared_when_one_file_leads_to_the_other() {
    let shared = |agents: Found<String>, claude: Found<String>| {
        let facts = Facts {
            agents,
            claude,
            ..bare()
        };
        state(&facts, "shared-instructions")
    };
    assert_eq!(shared(Found::NotThere, Found::NotThere), State::NothingToDo);
    assert_eq!(shared(text("Be kind."), Found::NotThere), State::Missing);
    assert_eq!(shared(Found::NotThere, text("Be kind.")), State::Missing);
    assert_eq!(shared(text("Be."), text("@AGENTS.md\n")), State::InPlace);
    assert_eq!(
        shared(text("Be."), text("See @./AGENTS.md")),
        State::InPlace
    );
    assert_eq!(shared(text("Be."), text("Be.")), State::InPlace);
    // Nobody read whether they agree.
    assert_eq!(shared(text("Be."), text("Do.")), State::Unknown);
    assert_eq!(shared(cannot(), text("Do.")), State::Unknown);
    let one = Facts {
        agents: text("Be."),
        claude: text("Be."),
        one_file: true,
        ..bare()
    };
    let found = says(&one, "shared-instructions").1;
    assert_eq!(found, "AGENTS.md and CLAUDE.md are one file");
    // An empty one tells nothing.
    let empty = Facts {
        agents: text("\n"),
        ..bare()
    };
    assert_eq!(state(&empty, "instructions"), State::Missing);
}

#[test]
fn a_script_that_cannot_run_is_to_be_corrected() {
    let facts = Facts {
        check: Found::There(false),
        setup: Found::There(false),
        pictures: Found::There(true),
        ..bare()
    };
    for key in ["check", "prepare", "pictures"] {
        assert_eq!(state(&facts, key), State::ToCorrect, "{key}");
    }
    let facts = Facts {
        check: Found::There(true),
        setup: Found::There(true),
        teardown: Found::There(true),
        pictures: Found::There(true),
        drawn_from: Found::There(false),
        // It counts for nothing once there is a script.
        only_here: words(&[".env"]),
        ..bare()
    };
    for key in ["check", "prepare", "pictures"] {
        assert_eq!(state(&facts, key), State::InPlace, "{key}");
    }
}

#[test]
fn a_worktree_that_would_do_without_something_says_what() {
    let facts = Facts {
        only_here: words(&[".env"]),
        describes_environment: true,
        ..bare()
    };
    let (state_of, found) = says(&facts, "prepare");
    assert_eq!(state_of, State::Missing);
    assert!(found.starts_with(".env is only in the main folder"));
    let facts = Facts {
        installs: true,
        ..bare()
    };
    assert_eq!(state(&facts, "prepare"), State::Missing);
    assert_eq!(state(&bare(), "prepare"), State::Unknown);
}

#[test]
fn mistakes_of_topics_are_named_up_to_a_few() {
    let with = |count: usize, problems: &[&str]| {
        let facts = Facts {
            topics: Ok(Written {
                count,
                problems: words(problems),
            }),
            ..bare()
        };
        (state(&facts, "topics"), says(&facts, "topics-mistakes"))
    };
    let (topics, mistakes) = with(0, &[]);
    assert_eq!((topics, mistakes.0), (State::Missing, State::NothingToDo));
    let (topics, mistakes) = with(2, &[]);
    assert_eq!((topics, mistakes.0), (State::InPlace, State::InPlace));
    let (_, mistakes) = with(5, &["a: 1", "b: 2", "c: 3", "d: 4", "e: 5"]);
    let expected = "a: 1; b: 2; c: 3; and 2 more".to_owned();
    assert_eq!(mistakes, (State::ToCorrect, expected));
}

#[test]
fn what_a_repository_makes_long_is_cut() {
    let facts = Facts {
        workflows: vec!["w".repeat(250); 10_000],
        topics: Ok(Written {
            count: 1,
            problems: vec!["é".repeat(100_000)],
        }),
        ..bare()
    };
    for line in lines(&facts) {
        assert!(line.found.chars().count() <= FOUND + 1, "{}", line.key);
    }
    assert!(says(&facts, "topics-mistakes").1.ends_with('…'));
    let names = words(&["a", "b", "c", "d", "e", "f", "g", "h"]);
    assert_eq!(named(&names), "a, b, c, d, e, f and 2 more");
}

#[test]
fn a_version_says_what_came_since() {
    let last = |is_elsewhere| LastVersion {
        name: "v0.2.0".to_owned(),
        since: 1,
        is_elsewhere,
    };
    let facts = Facts {
        version: Some(Some(last(false))),
        uses: vec![(Uses::Cargo, "Cargo.lock")],
        ..bare()
    };
    let expected = "v0.2.0 is the last one, 1 commit since".to_owned();
    assert_eq!(says(&facts, "versions"), (State::InPlace, expected));
    let elsewhere = Facts {
        version: Some(Some(last(true))),
        ..bare()
    };
    let (state_there, found) = says(&elsewhere, "versions");
    assert_eq!(state_there, State::InPlace);
    assert!(found.contains("on another branch"), "{found}");
    assert_eq!(state(&bare(), "versions"), State::Missing);
    // It is only known once it was looked for.
    assert_eq!(state(&facts, "dependencies"), State::Unknown);
}

#[test]
fn an_agent_is_offered_where_one_can_settle_it() {
    let offered = |facts: &Facts| -> Vec<&'static str> {
        let lines = lines(facts);
        let keys = KEYS.iter().zip(&lines);
        keys.filter(|(key, line)| requests::agent(key, line.state, facts).is_some())
            .map(|(key, _)| *key)
            .collect()
    };
    let expected = [
        "readme",
        "ignored",
        "instructions",
        "topics",
        "prepare",
        "check",
        "review",
        "areas",
        "pictures",
    ];
    assert_eq!(offered(&bare()), expected);
    // It is asked about where others may see it.
    let online = Facts {
        remotes: Some(vec![copy("origin", &["git@host.example:a/b"])]),
        sent_to: words(&["origin"]),
        uses: vec![(Uses::Npm, "package-lock.json")],
        agents: text("Be."),
        claude: text("Do."),
        ..bare()
    };
    let offered = offered(&online);
    for key in ["licence", "dependencies", "shared-instructions"] {
        assert!(offered.contains(&key), "{key}");
    }
    assert!(!offered.contains(&"online") && !offered.contains(&"instructions"));
}
