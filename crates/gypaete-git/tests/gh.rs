//! `GhCli` against a stand-in for `gh`: nothing here goes to GitHub.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use gypaete_git::{Audience, CheckOutcome, Forge, ForgeError, GhCli, NewPullRequest};

/// A stand-in for `gh`, in a directory that goes away with the test. It
/// writes down what it is run with, and does what the test says.
struct Fixture {
    root: PathBuf,
    gh: GhCli,
}

impl Fixture {
    fn new(does: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "gypaete-gh-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).expect("create the directory");
        let root = root.canonicalize().expect("a real path");
        let program = root.join("gh");
        let script = format!(
            "#!/bin/sh\n{{ printf '%s\\n' \"$@\"; echo \"in $PWD\"; echo \"repo=$GH_REPO \
             prompt=$GH_PROMPT_DISABLED\"; }} >\"$LOG\"\n{does}\n"
        );
        // Written by another process: a file this one wrote could still be
        // open in a child that another test starts, and could not be run.
        let mut install = Command::new("install")
            .args(["-m", "755", "/dev/stdin"])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .expect("install runs");
        let mut stdin = install.stdin.take().expect("a pipe");
        stdin.write_all(script.as_bytes()).expect("write it");
        drop(stdin);
        assert!(install.wait().expect("install ends").success());
        let gh = GhCli::new(program).env("LOG", root.join("log"));
        Self { root, gh }
    }

    fn was_run_with(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.root.join("log")).expect("it was run");
        log.lines().map(str::to_owned).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_pull_requests_of_a_branch_are_asked_for_where_its_repository_is() {
    let fixture = Fixture::new(r#"echo '[{"number":12,"state":"MERGED","title":"One"}]'"#);
    let found = fixture
        .gh
        .pull_requests(&fixture.root, "--web")
        .expect("read");
    assert_eq!((found.len(), found[0].number), (1, 12));
    let run = fixture.was_run_with();
    // A branch that is called like an option is not one.
    assert_eq!(run[..4], ["pr", "list", "--head=--web", "--state=all"]);
    assert_eq!(
        run[run.len() - 2..],
        [
            format!("in {}", fixture.root.display()),
            "repo= prompt=1".to_owned()
        ]
    );

    let fixture = Fixture::new("echo '[{\"state\":\"OPEN\"}]'");
    let odd = fixture.gh.pull_requests(&fixture.root, "a");
    assert!(matches!(odd, Err(ForgeError::Unexpected { .. })), "{odd:?}");
}

#[test]
fn a_pull_request_is_opened_with_the_words_it_is_given() {
    let fixture = Fixture::new(
        "cat >\"$LOG.text\"\necho 'Creating it' >&2\necho https://github.com/a/b/pull/7",
    );
    let new = NewPullRequest {
        head: "fix",
        base: "main",
        title: "--it's \"$HOME\"",
        text: "One line.\n\nAnd `another`.",
        draft: true,
    };
    assert_eq!(fixture.gh.open(&fixture.root, new).expect("opened"), 7);
    let run = fixture.was_run_with();
    assert_eq!(
        run[..7],
        [
            "pr",
            "create",
            "--base=main",
            "--head=fix",
            "--title=--it's \"$HOME\"",
            "--body-file=-",
            "--draft"
        ]
    );
    let text = std::fs::read_to_string(fixture.root.join("log.text")).expect("its text");
    assert_eq!(text, "One line.\n\nAnd `another`.\n");
}

#[test]
fn the_checks_and_the_log_of_one_are_read() {
    let fixture = Fixture::new(
        r#"case $1 in
        pr) echo '[{"name":"tests","workflow":"CI","bucket":"fail",
            "link":"https://github.com/a/b/actions/runs/1/job/23"}]' ;;
        run) printf 'tests\tRun\t2026-12-10T15:46:59.1317675Z it broke\n' ;;
        esac"#,
    );
    let checks = fixture.gh.checks(&fixture.root, 7).expect("read");
    assert_eq!(checks[0].outcome, CheckOutcome::Failed);
    let log = fixture.gh.failed_log(&fixture.root, &checks[0].job);
    assert_eq!(log.expect("read"), "it broke");
    let run = fixture.was_run_with();
    assert_eq!(run[..4], ["run", "view", "--job=23", "--log-failed"]);
}

#[test]
fn what_keeps_gh_from_answering_is_said_with_what_to_do() {
    let why = |does: &str| {
        let fixture = Fixture::new(does);
        let error = fixture.gh.checks(&fixture.root, 7).expect_err("refused");
        let root = fixture.root.display().to_string();
        error.to_string().replace(&root, "HERE")
    };
    let sign_in = "gh is not signed in to GitHub: run `gh auth login` in a terminal, and try again";
    assert_eq!(
        why("echo 'To get started, run: gh auth login' >&2; exit 4"),
        sign_in
    );
    assert_eq!(
        why("echo 'HTTP 401: Bad credentials (https://api.github.com/graphql)' >&2; exit 1"),
        sign_in
    );
    let not_there = "no remote of HERE is a repository of GitHub";
    assert_eq!(why("echo 'no git remotes found' >&2; exit 1"), not_there);
    assert_eq!(
        why(
            "echo 'none of the git remotes configured for this repository point to a known \
             GitHub host.' >&2; exit 1"
        ),
        not_there
    );
    assert_eq!(
        why("echo 'GraphQL: Could not resolve to a PullRequest' >&2; exit 1"),
        "GitHub refused: GraphQL: Could not resolve to a PullRequest"
    );

    let missing = GhCli::new("/nowhere/at/all/gh").checks(Path::new("/"), 7);
    let missing = missing.expect_err("it is not there");
    assert!(matches!(missing, ForgeError::Missing), "{missing:?}");
    assert!(missing.to_string().contains("https://cli.github.com"));
    // Which is not said when it is the repository that is gone.
    let gone = GhCli::new("/nowhere/at/all/gh").checks(Path::new("/nowhere"), 7);
    assert_eq!(
        gone.expect_err("nothing there").to_string(),
        "GitHub refused: /nowhere is no longer there"
    );
}

#[test]
fn the_repository_is_told_with_who_can_read_it() {
    let told = |answer: &str| {
        let fixture = Fixture::new(&format!("echo '{answer}'"));
        fixture.gh.repository(&fixture.root).expect("read")
    };
    let public =
        told(r#"{"nameWithOwner":"ada/app","visibility":"PUBLIC","mergeCommitAllowed":true}"#);
    assert_eq!(public.name, "ada/app");
    assert_eq!(public.audience, Audience::Everyone);
    assert!(public.merge_commits);
    let private = told(r#"{"nameWithOwner":"ada/app","visibility":"PRIVATE"}"#);
    assert_eq!(private.audience, Audience::Members);
    assert!(!private.merge_commits);
    assert_eq!(
        told(r#"{"visibility":"SECRET"}"#).audience,
        Audience::Unknown
    );
}

#[test]
fn only_the_commit_that_was_agreed_to_is_merged() {
    let fixture = Fixture::new("");
    let merged = fixture.gh.merge(&fixture.root, 7, "16e6af1");
    merged.expect("merged");
    let run = fixture.was_run_with();
    assert_eq!(
        run[..5],
        ["pr", "merge", "7", "--merge", "--match-head-commit=16e6af1"]
    );
    // Neither past the rules of the repository, nor later by itself, nor with
    // the branch.
    assert_eq!(run.len(), 7, "{run:?}");
}
