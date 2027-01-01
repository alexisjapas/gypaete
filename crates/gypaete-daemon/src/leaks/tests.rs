use super::*;

fn leak(path: &str, line: u32, kind: &str) -> Leak {
    Leak {
        path: path.to_owned(),
        line,
        kind: kind.to_owned(),
        commit: String::new(),
    }
}

fn sh(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[test]
fn only_what_kind_and_where_is_read_of_a_report() {
    let report = br#"[
        {"RuleID": "gypaete-home", "File": "a b", "StartLine": 3, "Commit": "c1",
         "Match": "hidden", "Secret": "hidden"},
        {"RuleID": "github-pat"},
        {"RuleID": "generic-api-key", "File": "x\u0007y", "StartLine": -1}
    ]"#;
    let read = read_report(report).expect("a report");
    assert_eq!(
        read,
        [
            Leak {
                commit: "c1".to_owned(),
                ..leak("a b", 3, "home directory of someone")
            },
            leak("", 0, "github pat"),
            leak("xy", 0, "password or key"),
        ]
    );
    assert!(!format!("{read:?}").contains("hidden"));
    assert_eq!(read_report(b"null"), Some(Vec::new()));
    assert_eq!(read_report(b""), None);
}

#[test]
fn a_line_of_a_script_says_where_or_only_what() {
    assert_eq!(
        read_line("src/a.rs:12: a key"),
        leak("src/a.rs", 12, "a key")
    );
    assert_eq!(read_line("a: b:4: a key"), leak("", 0, "a: b:4: a key"));
    assert_eq!(read_line("a key: it works"), leak("", 0, "a key: it works"));
    assert_eq!(read_line(":4: a key"), leak("", 0, ":4: a key"));
    assert_eq!(
        read_line(&"x".repeat(500)).kind.chars().count(),
        KIND_CHARACTERS
    );
}

#[test]
fn a_place_is_told_once_and_the_rest_is_counted() {
    let mut finding = Finding::default();
    finding.found.push(leak("b", 1, "key"));
    finding.found.push(leak("a", 2, "key"));
    finding.found.push(Leak {
        commit: "c1".to_owned(),
        ..leak("a", 2, "key")
    });
    let told = finding.told(Looked::WithScript);
    assert_eq!(told.found, [leak("a", 2, "key"), leak("b", 1, "key")]);
    assert_eq!(told.more, 0);

    let mut finding = Finding::default();
    let lines = 0..u32::try_from(MOST_TOLD).expect("a few") + 7;
    finding
        .found
        .extend(lines.map(|line| leak("a", line, "e-mail address")));
    finding.found.push(leak("b", 1, "key"));
    let told = finding.told(Looked::WithScript);
    assert_eq!((told.found.len(), told.more), (MOST_TOLD, 8));
    // What matters the most is not among those that are only counted.
    assert_eq!(told.found.last(), Some(&leak("b", 1, "key")));
}

#[test]
fn a_word_of_the_user_is_found_whatever_its_case_and_never_told() {
    let words = ["zoé".to_owned()];
    let line = Added::Line {
        path: "a",
        number: 4,
        text: "by ZOÉ, in Mars",
    };
    let found = word_in(&words, "c1", line).expect("it is there");
    assert_eq!((found.path.as_str(), found.line), ("a", 4));
    assert!(!format!("{found:?}").to_lowercase().contains("zoé"));
    assert!(word_in(&words, "c1", Added::Message("Zoé did")).is_some());
    let path = word_in(&words, "c1", Added::Path("by/zoé.txt")).expect("it is there");
    // Where it is would tell it.
    assert!(!format!("{path:?}").contains("zoé"));
    assert!(word_in(&words, "c1", Added::Message("zoo")).is_none());
}

#[test]
fn a_program_that_lasts_is_ended_with_what_it_started() {
    let begun = Instant::now();
    let limit = Limit::of(Duration::from_millis(200));
    let ended = run(sh("sleep 60 & sleep 60"), limit);
    assert!(ended.is_err_and(|why| why.contains("took more than")));
    assert!(begun.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_program_that_closes_what_it_writes_is_ended_all_the_same() {
    let begun = Instant::now();
    let limit = Limit::of(Duration::from_millis(200));
    let ended = run(sh("exec >&- 2>&-; sleep 60"), limit);
    assert!(ended.is_err_and(|why| why.contains("took more than")));
    assert!(begun.elapsed() < Duration::from_secs(20));
}

#[test]
fn what_a_program_leaves_behind_ends_with_it() {
    let begun = Instant::now();
    // It holds what is read, or lets go of it.
    for apart in ["", ">&- 2>&-"] {
        let script = format!("sleep 60 {apart} & echo $!; exit 1");
        let ended = run(sh(&script), Limit::of(Duration::from_secs(30))).expect("it ends");
        assert_eq!(ended.code, Some(1));
        let left = String::from_utf8(ended.written).expect("a number");
        // Gone, or waited for by nobody, as soon as the signal reached it.
        let goes_on = || {
            let status = std::fs::read_to_string(format!("/proc/{}/stat", left.trim()));
            status.is_ok_and(|status| !status.contains(") Z "))
        };
        while goes_on() {
            assert!(begun.elapsed() < Duration::from_secs(20), "it goes on");
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert!(begun.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_name_does_not_change_how_the_rest_is_read() {
    assert_eq!(shown("a\u{202e}gnp.\u{200b}b\u{7}", 50), "agnp.b");
    // Nor do colors leave something of theirs.
    let colored = "\u{1b}[90m3:04\u{1b}[0m \u{1b}[1;31mFTL\u{1b}[0m x[31m \u{1b}[";
    assert_eq!(shown(colored, 50), "3:04 FTL x[31m");
}

#[test]
fn the_names_that_are_passed_over_are_read_as_they_are_written() {
    let patterns: Vec<&str> = passed_over().collect();
    assert_eq!(patterns.len(), PASSED_OVER.matches("'''").count() / 2);
    assert_eq!(NAMES.passed_over.len(), patterns.len());
    assert_eq!(NAMES.ordinary.len(), patterns.len());
    assert!(patterns.contains(&DOCUMENTS));
}

#[test]
fn a_program_that_writes_too_much_ends_and_it_is_said() {
    let limit = Limit::of(Duration::from_secs(20));
    let script = format!("head -c {} /dev/zero; echo no >&2; exit 3", MOST_BYTES + 9);
    let ended = run(sh(&script), limit).expect("it ends");
    assert!(ended.more);
    assert_eq!(ended.written.len() as u64, MOST_BYTES);
    assert_eq!((ended.code, ended.said.as_str()), (Some(3), "no"));
}

#[test]
fn the_rules_of_gypaete_can_be_on_top_of_those_of_a_repository() {
    assert_eq!(RULES.matches(ON_TOP).count(), 1);
    for (rule, _) in KINDS {
        assert!(RULES.contains(&format!("id = \"{rule}\"")), "{rule}");
    }
    let command = betterleaks(
        Path::new("betterleaks"),
        Path::new("/"),
        &["aa".to_owned(), "^bb".to_owned()],
        Rules::OursBeside(".gitleaks.toml"),
        Limit::of(LONGEST),
    );
    let env = |name: &str| {
        let mut set = command.get_envs().filter(|(key, _)| *key == name);
        set.next().and_then(|(_, value)| value)
    };
    let rules = env("BETTERLEAKS_CONFIG_TOML").and_then(|rules| rules.to_str());
    let rules = rules.expect("it is given rules");
    assert!(rules.contains("[extend]\npath = \".gitleaks.toml\"\n"));
    assert_eq!(env("BETTERLEAKS_CONFIG"), None);
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_string_lossy())
        .collect();
    assert!(args.contains(&"--log-opts=--diff-merges=remerge aa ^bb".into()));
    // Nobody is asked whether a key works.
    assert!(args.contains(&"--validation=false".into()));
}
