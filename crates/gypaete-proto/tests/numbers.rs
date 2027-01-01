//! A number of the schema keeps its meaning for good. Two branches that each
//! take the next free one meet when they are merged, and whoever resolves it
//! has to give another number to the one that `main` does not have: the
//! programs built from `main` already use the other.
//!
//! What `main` has is asked of git, here and on the remote. Without git or
//! without these branches, as in a Nix build, there is nothing to compare with.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// The branches whose builds are in use.
const PUBLISHED: [&str; 2] = ["main", "origin/main"];

/// What has a number in a schema: a field, or a value of an enum.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Numbered {
    /// Empty for the value of an enum.
    kind: String,
    name: String,
}

/// By the message or the enum it is in, and its number.
type Numbers = BTreeMap<(String, u32), Numbered>;

/// Reads the numbers of a schema, which is one that `protoc` accepts.
fn numbers_of(schema: &str) -> Numbers {
    let code: String = schema
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ");
    let mut numbers = Numbers::new();
    // What is open, with its name where it has numbers of its own: those of
    // a `oneof` are of the message it is in.
    let mut open: Vec<Option<String>> = Vec::new();
    let mut said = String::new();
    for letter in code.chars() {
        match letter {
            '{' => {
                let mut words = said.split_whitespace();
                let of_its_own = matches!(words.next(), Some("message" | "enum"));
                open.push(words.next().filter(|_| of_its_own).map(str::to_owned));
                said.clear();
            }
            '}' => {
                open.pop();
                said.clear();
            }
            ';' => {
                if let Some((number, what)) = numbered(&said) {
                    let within: Vec<&str> = open.iter().flatten().map(String::as_str).collect();
                    numbers.insert((within.join("."), number), what);
                }
                said.clear();
            }
            letter => said.push(letter),
        }
    }
    numbers
}

/// `repeated string names = 4`, without what is between brackets.
fn numbered(said: &str) -> Option<(u32, Numbered)> {
    let (declared, number) = said.split('[').next()?.split_once('=')?;
    let number = number.trim().parse().ok()?;
    let mut words: Vec<&str> = declared.split_whitespace().collect();
    let name = words.pop()?.to_owned();
    let kind = words.join(" ");
    Some((number, Numbered { kind, name }))
}

/// The numbers of `now` that had another meaning in `before`, in words. One
/// that is only in one of them was added or removed, and another name with
/// the same type is taken for a new name, unless the former one went to
/// another number.
fn changed(before: &Numbers, now: &Numbers) -> Vec<String> {
    let is_elsewhere = |within: &str, number: u32, name: &str| {
        let mut all = now.iter();
        all.any(|((other, at), what)| other == within && *at != number && what.name == name)
    };
    let both = before
        .iter()
        .filter_map(|(at, was)| Some((at, was, now.get(at)?)));
    both.filter(|((within, number), was, is)| {
        was.kind != is.kind || was.name != is.name && is_elsewhere(within, *number, &was.name)
    })
    .map(|((within, number), was, is)| {
        format!(
            "{number} of {within} was `{} {}`, and is `{} {}`",
            was.kind, was.name, is.kind, is.name
        )
    })
    .collect()
}

/// What git prints, or nothing when it fails.
fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(arguments)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

/// The numbers that the schema has on a branch, if there is such a branch.
fn numbers_on(branch: &str) -> Option<Numbers> {
    let files = git(&["ls-tree", "--name-only", branch, "proto/"])?;
    let mut numbers = Numbers::new();
    for file in files.lines() {
        let schema = git(&["show", &format!("{branch}:./{file}")])?;
        numbers.extend(numbers_of(&schema));
    }
    Some(numbers)
}

fn numbers_here() -> Numbers {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("proto");
    let mut numbers = Numbers::new();
    for entry in std::fs::read_dir(directory).expect("the schema is there") {
        let schema = std::fs::read_to_string(entry.expect("an entry").path());
        numbers.extend(numbers_of(&schema.expect("it is read")));
    }
    numbers
}

#[test]
fn a_number_means_what_it_means_on_main() {
    let here = numbers_here();
    assert!(here.len() > 100, "the schema is read: {}", here.len());
    for branch in PUBLISHED {
        let Some(there) = numbers_on(branch) else {
            continue;
        };
        assert!(there.len() > 100, "{branch} is read: {}", there.len());
        let changed = changed(&there, &here);
        assert!(
            changed.is_empty(),
            "numbers of the protocol do not mean what they mean on {branch}:\n  {}\nPrograms \
             built from {branch} are in use: they would misread these, or hang up. Leave them as \
             {branch} has them, and give the next free number to what this branch adds.",
            changed.join("\n  ")
        );
    }
}

#[test]
fn a_number_that_two_branches_took_is_seen() {
    let of = |fields: &str| {
        numbers_of(&format!(
            "message Worktree {{ string name = 1; // = 2;\n oneof more {{ {fields} }} }}"
        ))
    };
    let main = of("repeated OtherMain mains = 13;");
    assert_eq!(main.len(), 2, "{main:?}");
    // What the merge of two branches did once.
    let merged = of("optional bool leaks = 13; repeated OtherMain mains = 16;");
    assert_eq!(
        changed(&main, &merged),
        ["13 of Worktree was `repeated OtherMain mains`, and is `optional bool leaks`"]
    );
    // What it had to do.
    let merged = of("repeated OtherMain mains = 13; optional bool leaks = 16;");
    assert_eq!(changed(&main, &merged), [""; 0]);

    // Of the same type, only the former name tells.
    let main = of("string head = 2;");
    assert_eq!(
        changed(&main, &of("string seen = 2; string head = 3;")).len(),
        1
    );
    assert_eq!(changed(&main, &of("string commit = 2;")), [""; 0]);
}
