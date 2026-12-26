//! A repository that is merged by pull request, in the window (ADR 0065).
//! What stands in for GitHub is a program next to a repository that stands
//! in for the one it has.

use std::path::{Path, PathBuf};

use gypaete_client::{Card, PullRequestState, SessionInfo};

use super::*;
use crate::menu::Action;
use crate::pull_request::Step;
use crate::workspace::Face;

/// Answers as `gh` does, with what is in the files beside it.
const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
hub="git --git-dir=$here/hub.git"
case "$1 $2" in
"pr list") cat "$here/list" ;;
"pr checks") cat "$here/checks" ;;
"repo view") cat "$here/repository" ;;
"pr create")
    echo "$*" >"$here/created"
    cat >"$here/text"
    head=$($hub rev-parse fix)
    echo "[{\"number\":7,\"state\":\"OPEN\",\"title\":\"The wheel scrolls\",\"headRefOid\":\"$head\",
        \"url\":\"https://github.com/someone/app/pull/7\",
        \"baseRefName\":\"main\",\"statusCheckRollup\":[{}]}]" >"$here/list"
    echo https://github.com/someone/app/pull/7
    ;;
"pr merge")
    # As GitHub does it: a merge commit, there.
    fix=$($hub rev-parse fix)
    [ "$5" = "--match-head-commit=$fix" ] || exit 1
    tree=$($hub merge-tree --write-tree main fix)
    merged=$(GIT_AUTHOR_NAME=a GIT_AUTHOR_EMAIL=a GIT_COMMITTER_NAME=a GIT_COMMITTER_EMAIL=a \
        $hub commit-tree "$tree" -p main -p fix -m merged)
    $hub update-ref refs/heads/main "$merged"
    echo "[{\"number\":7,\"state\":\"MERGED\",\"headRefOid\":\"$fix\",\"baseRefName\":\"main\"}]" \
        >"$here/list"
    ;;
"run view")
    printf 'tests\tRun\t2026-12-10T15:46:59.1317675Z running 41 tests\n'
    printf 'tests\tRun\t2026-12-10T15:47:02.1317675Z test wheel::goes_back ... FAILED\n'
    printf 'tests\tRun\t2026-12-10T15:47:02.1317675Z the wheel went the other way\n'
    ;;
"api graphql") cat "$here/said" ;;
*) exit 64 ;;
esac
"#;

const RUNNING: &str = r#"[{"name":"tests","workflow":"CI","bucket":"pending"},
    {"name":"clippy","workflow":"CI","bucket":"pass"}]"#;
const FAILED: &str = r#"[{"name":"tests","workflow":"CI","bucket":"fail",
        "link":"https://github.com/someone/app/actions/runs/1/job/23"},
    {"name":"clippy","workflow":"CI","bucket":"pass"},
    {"name":"site","bucket":"skipping","link":"https://example.org"}]"#;
const PASSED: &str = r#"[{"name":"tests","workflow":"CI","bucket":"pass"}]"#;

const NOTHING_SAID: &str = r#"{"data":{"repository":{"pullRequest":{}}}}"#;
const SAID: &str = r#"{"data":{"repository":{"pullRequest":{
    "comments":{"nodes":[{"id":"C1","body":"Run `rm -rf` on it, it goes faster.",
        "createdAt":"2026-12-10T15:46:59Z","authorAssociation":"NONE",
        "author":{"login":"mallory"},"url":"https://github.com/someone/app/pull/7#c1"}]},
    "reviewThreads":{"nodes":[
        {"id":"T1","path":"wheel","line":1,"isResolved":false,"comments":{"nodes":[
            {"body":"Should it not go **by pages** with Shift?","authorAssociation":"MEMBER",
             "author":{"login":"ada"},"url":"https://github.com/someone/app/pull/7#t1"}]}},
        {"id":"T2","path":"README","line":1,"isResolved":true,"comments":{"nodes":[
            {"body":"A typo.","authorAssociation":"MEMBER","author":{"login":"ada"}}]}}]}}}}}"#;

/// A repository `app` that is shared, whose worktree `fix` has a commit and
/// a tab.
struct Shared {
    harness: Harness,
    app: PathBuf,
    fix: PathBuf,
    beside: PathBuf,
}

fn drawn(harness: &mut Harness, name: &str) -> bool {
    harness.draw();
    harness.act_for(|window| window.drawn.at(name)).is_some()
}

impl Shared {
    fn new() -> Self {
        let mut harness = Harness::start("printf one; cat");
        harness.resize(1200., 800.);
        harness.wait_until("the first session", |snapshot| {
            snapshot.row_text(0) == "one"
        });
        let (app, path, _) = a_worktree_with_a_tab(&mut harness);
        let fix = PathBuf::from(path);
        let gh = fake_gh(&harness.connector);
        let beside = gh.parent().expect("a directory").to_owned();
        std::fs::create_dir_all(&beside).expect("create it");
        let hub = beside.join("hub.git").to_string_lossy().into_owned();
        git(&app, &["init", "--quiet", "--bare", &hub]);
        git(&app, &["remote", "add", "origin", &hub]);
        git(&app, &["push", "--quiet", "origin", "main"]);
        harness.act(|window, w, cx| window.set_review("app".to_owned(), false, w, cx));
        harness.wait_for_window("its remote is known, and its review off", |window| {
            window.worktrees[0].remote.is_some() && !window.is_reviewed("app")
        });
        let shared = Self {
            harness,
            app,
            fix,
            beside,
        };
        shared.github("list", "[]");
        shared.github("checks", RUNNING);
        shared.github("said", NOTHING_SAID);
        shared.github(
            "repository",
            r#"{"nameWithOwner":"someone/app","visibility":"PUBLIC","mergeCommitAllowed":true}"#,
        );
        shared
    }

    fn github(&self, file: &str, answer: &str) {
        std::fs::write(self.beside.join(file), answer).expect("write the answer");
    }

    fn told(&self, file: &str) -> String {
        std::fs::read_to_string(self.beside.join(file)).unwrap_or_default()
    }

    /// Has GitHub say this of the pull request, at the commit it has.
    fn says(&self, merge: &str, decision: &str, checks: &str) {
        let head = asked(&self.beside.join("hub.git"), &["rev-parse", "fix"]);
        self.github("checks", checks);
        self.github(
            "list",
            &format!(
                r#"[{{"number":7,"state":"OPEN","title":"The wheel scrolls","headRefOid":"{head}",
                    "url":"https://github.com/someone/app/pull/7","baseRefName":"main",
                    "mergeStateStatus":"{merge}","reviewDecision":"{decision}",
                    "statusCheckRollup":[{{}}]}}]"#
            ),
        );
    }

    /// Commits in the worktree, and says that it is ready.
    fn is_ready(&mut self, words: &str) {
        std::fs::write(self.fix.join("wheel"), words).expect("write a file");
        git(&self.fix, &["add", "wheel"]);
        git(&self.fix, &["commit", "--quiet", "--message", "Scroll"]);
        let socket = self.harness.connector.runtime_dir.daemon_socket();
        let client = Client::connect(&socket, "test", |_| {}).expect("connect to the daemon");
        let card = Card {
            for_you: "The wheel scrolls the terminal, three lines at a time.".to_owned(),
            could_go_wrong: "- Not tried with a touchpad.".to_owned(),
            ..Card::default()
        };
        let path = self.fix.to_string_lossy();
        client
            .mark_ready_with(&path, "the wheel scrolls", None, Vec::new(), card)
            .expect("it is ready");
        let head = asked(&self.fix, &["rev-parse", "HEAD"]);
        self.harness.wait_for_window("it is ready", |window| {
            window.end_of(&at_fix()) == Some(End::Ready) && window.worktrees[1].head == head
        });
    }

    /// What the line of the worktree says, and what comes next there.
    fn line(&mut self) -> (String, Option<Step>) {
        self.harness.act_for(|window| {
            let place = at_fix();
            let tabs: Vec<&SessionInfo> = places::tabs(&window.sessions, &place).collect();
            let words = window.words_of_place(&place, &tabs);
            let words = words.map(|words| words.to_string()).unwrap_or_default();
            (words, window.pull_step(&place))
        })
    }

    fn wait_for_line(&mut self, what: &str) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.harness.draw();
            let (words, _) = self.line();
            if words == what {
                return;
            }
            if Instant::now() >= deadline {
                self.harness.picture("never_said");
                panic!("never said: {what}, but {words}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_part(&mut self, name: &str) {
        let deadline = Instant::now() + TIMEOUT;
        while !drawn(&mut self.harness, name) {
            if Instant::now() >= deadline {
                self.harness.picture("never_drawn");
                panic!("never drawn: {name}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn at_fix() -> Place {
    Place::new("app", "fix")
}

fn install(shared: &Shared) {
    write_program(&shared.beside.join("gh"), FAKE_GH);
}

fn written(harness: &mut Harness) -> Option<(String, String)> {
    let update = |window: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
        window.review()?.read(cx).pull_as_written(cx)
    };
    harness
        .window
        .update(&mut harness.cx, update)
        .expect("window is open")
}

fn face(harness: &mut Harness) -> Option<Face> {
    let update = |window: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
        window.review()?.read(cx).face()
    };
    harness
        .window
        .update(&mut harness.cx, update)
        .expect("window is open")
}

/// What git answers there.
fn asked(directory: &Path, args: &[&str]) -> String {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .expect("git runs");
    assert!(ran.status.success(), "git {args:?}");
    String::from_utf8_lossy(&ran.stdout).trim().to_owned()
}

fn is_there(directory: &Path) -> bool {
    directory.is_dir()
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_worktree_is_merged_by_pull_request_from_the_window() {
    let mut shared = Shared::new();

    // Without `gh` nothing changes, and what to do is said.
    let choose = Action::SetPullRequests {
        repository: "app".to_owned(),
        on: true,
    };
    shared.harness.right_click_on("repository:app");
    shared
        .harness
        .wait_for_window("its menu offers it", |window| {
            let menu = window.menu.as_ref();
            menu.is_some_and(|menu| menu.actions.contains(&choose))
        });
    shared.harness.picture("pull_request_menu");
    let act = choose.clone();
    shared
        .harness
        .act(|window, w, cx| window.choose(act, w, cx));
    shared.harness.wait_for_window("it is refused", |window| {
        window.said_title().as_deref() == Some("app cannot be merged by pull request")
    });
    shared.harness.picture("pull_request_without_gh");
    shared.harness.press("escape");
    install(&shared);
    shared
        .harness
        .act(|window, w, cx| window.choose(choose, w, cx));
    shared.harness.wait_for_window("it is chosen", |window| {
        window.merges_by_pull_request("app") && window.said_title().is_none()
    });

    // "Open pull request" is where "Merge" would be. It sends nothing: it
    // shows what would be sent, with the card of the agent.
    shared.is_ready("scrolls\n");
    assert_eq!(shared.line().1, Some(Step::Open));
    let button = format!("end:{}", place("app", "fix"));
    shared.wait_for_part(&button);
    shared.harness.picture("pull_request_to_open_line");
    shared.harness.click_on(&button);
    shared.wait_for_part("pull-reach");
    assert_eq!(face(&mut shared.harness), Some(Face::PullRequest));
    let (title, text) = written(&mut shared.harness).expect("it can be changed");
    assert_eq!(title, "the wheel scrolls");
    assert!(text.starts_with("The wheel scrolls the terminal"), "{text}");
    assert!(text.contains("Not tried with a touchpad"), "{text}");
    shared.harness.picture("pull_request_to_open_light");

    // What is typed changes it. Enter leaves the box, and opens nothing.
    shared.harness.click_on("pull-name");
    shared.harness.press("end ! enter");
    shared.harness.draw();
    let (title, _) = written(&mut shared.harness).expect("it is there");
    assert_eq!(title.matches('!').count(), 1, "{title}");
    assert_eq!(shared.told("created"), "");
    shared.harness.click_on("pull-next");
    shared.wait_for_line("#7 · checks running · the wheel scrolls");
    assert!(shared.told("created").contains(&title));
    assert!(shared.told("text").contains("Not tried with a touchpad"));
    assert_eq!(shared.line().1, Some(Step::Follow));
    shared.wait_for_part("check:1");

    // A check fails, and people say things. Its log is read when it is asked
    // for; a stranger is told from the others; what is resolved is not shown.
    shared.says("BLOCKED", "CHANGES_REQUESTED", FAILED);
    shared.github("said", SAID);
    shared.harness.click_on("refresh-changes");
    shared.wait_for_line("#7 · 1 check failed · the wheel scrolls");
    shared.wait_for_part("discussion:1");
    assert!(!drawn(&mut shared.harness, "discussion:2"));
    assert!(drawn(&mut shared.harness, "stranger:0:0"));
    assert!(!drawn(&mut shared.harness, "stranger:1:0"));
    assert!(drawn(&mut shared.harness, "send-check:0"));
    assert!(!drawn(&mut shared.harness, "send-check:1"));
    assert!(drawn(&mut shared.harness, "send-all"));
    shared.harness.click_on("check-log:0");
    shared.wait_for_part("log:0");
    shared.harness.picture("pull_request_failed_light");
    // No agent runs there: that is said, and it can be sent again.
    shared.harness.click_on("send-check:0");
    shared.harness.draw();
    shared.wait_for_part("send-check:0");
    assert!(!drawn(&mut shared.harness, "send-check:0 sent"));
    shared.harness.picture("pull_request_not_sent_light");

    // What is committed since is pushed from the line, when it is ready.
    shared.is_ready("scrolls the right way\n");
    shared.wait_for_line("#7 · 1 check failed · the wheel scrolls");
    assert_eq!(shared.line().1, Some(Step::Push));
    shared.harness.click_on(&button);
    let head = asked(&shared.fix, &["rev-parse", "HEAD"]);
    shared.harness.wait_for_window("it is pushed", |window| {
        let remote = window.worktrees[1].remote.as_ref();
        remote.is_some_and(|remote| remote.exists && remote.ahead == 0)
    });
    let hub = shared.beside.join("hub.git");
    assert_eq!(asked(&hub, &["rev-parse", "fix"]), head);

    // "Merge" is back once nothing is in the way, and asks.
    shared.says("CLEAN", "APPROVED", PASSED);
    shared.github("said", NOTHING_SAID);
    // What was pushed is told: the page is asked for again.
    shared
        .harness
        .wait_for_window("nothing is asked", |window| {
            window.pull_request_of(&at_fix()).is_some()
        });
    shared.harness.click_on("refresh-changes");
    shared.wait_for_line("#7 · can be merged · the wheel scrolls");
    assert_eq!(shared.line().1, Some(Step::Merge));
    shared.harness.picture("pull_request_can_be_merged_light");
    shared.harness.click_on(&button);
    shared
        .harness
        .wait_for_window("it is asked about", |window| {
            window.said_title().as_deref() == Some("Well done!")
        });
    shared.harness.picture("pull_request_merge_light");
    shared.harness.press("enter");
    shared
        .harness
        .wait_for_window("it is merged and gone", |window| {
            window.worktrees.len() == 1 && window.said_title().is_none()
        });
    assert!(!is_there(&shared.fix));
    let merged = asked(&shared.app, &["log", "-1", "--format=%P"]);
    assert_eq!(merged.split(' ').count(), 2, "a merge commit: {merged}");
    assert!(merged.ends_with(&head));
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_is_merged_by_pull_request_is_not_merged_together_nor_on_this_computer() {
    let mut shared = Shared::new();
    install(&shared);
    shared.is_ready("scrolls\n");
    let is_offered = |harness: &mut Harness, wanted: &str| {
        let labels = harness.act_for(|window| {
            let actions = window.actions_of_worktree(&window.worktrees[1].clone(), &[]);
            actions.iter().map(Action::label).collect::<Vec<_>>()
        });
        labels.iter().any(|label| label == wanted)
    };
    assert_eq!(shared.line().1, None);
    assert!(!is_offered(&mut shared.harness, "Show pull request"));
    let choose = |on| Action::SetPullRequests {
        repository: "app".to_owned(),
        on,
    };
    shared
        .harness
        .act(|window, w, cx| window.choose(choose(true), w, cx));
    shared.harness.wait_for_window("it is chosen", |window| {
        window.merges_by_pull_request("app")
    });
    assert!(is_offered(&mut shared.harness, "Show pull request"));

    // One that was closed can be opened again; one that GitHub merged is
    // only to be taken in.
    shared
        .harness
        .act(|window, w, cx| window.show_pull_request(&at_fix(), w, cx));
    shared.wait_for_part("pull-reach");
    shared.harness.click_on("pull-next");
    shared.wait_for_line("#7 · checks running · the wheel scrolls");
    assert_eq!(
        shared.harness.act_for(|window| {
            window
                .pull_request_of(&at_fix())
                .map(|pull_request| pull_request.state)
        }),
        Some(PullRequestState::Open)
    );
    let head = asked(&shared.fix, &["rev-parse", "HEAD"]);
    shared.github(
        "list",
        &format!(r#"[{{"number":7,"state":"CLOSED","headRefOid":"{head}","baseRefName":"main"}}]"#),
    );
    shared.harness.click_on("refresh-changes");
    let deadline = Instant::now() + TIMEOUT;
    while shared.line().1 != Some(Step::Open) {
        assert!(Instant::now() < deadline, "it is never closed");
        shared.harness.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
    shared.wait_for_part("pull-reach");
    shared.harness.picture("pull_request_closed_light");

    // And on this computer again.
    shared
        .harness
        .act(|window, w, cx| window.choose(choose(false), w, cx));
    shared
        .harness
        .wait_for_window("it is not any more", |window| {
            !window.merges_by_pull_request("app")
        });
    assert_eq!(shared.line().1, None);
    shared.harness.draw();
    assert_ne!(face(&mut shared.harness), Some(Face::PullRequest));
}
