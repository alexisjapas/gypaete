//! What is told of repositories that git made, as the page asks for it.

use std::process::Command;
use std::sync::Arc;

use gypaete_git::{GhCli, GitCli};
use gypaete_proto::{SetupDirect, SetupDone, SetupLine, VersionMade, VersionPlan};

use super::look::tests::Folder;
use super::programs::tests::stand_in;
use super::*;
use crate::LeakTools;

/// A repository called `app`, known to a data directory of its own.
struct Project {
    folder: Folder,
    all: Repositories,
}

const SETTINGS: [(&str, &str); 6] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_AUTHOR_NAME", "Test"),
    ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
    ("GIT_COMMITTER_NAME", "Test"),
    ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
];

impl Project {
    fn new(name: &str) -> Self {
        Self::with(name, LeakTools::default())
    }

    fn with(name: &str, tools: LeakTools) -> Self {
        let folder = Folder::new(name);
        std::fs::create_dir(folder.path().join("app")).expect("a directory");
        let git = SETTINGS
            .into_iter()
            .fold(GitCli::default(), |git, (name, value)| git.env(name, value));
        let programs = Programs::new(Some(folder.path().join("programs").into()));
        // Nothing here asks it anything.
        let forge = Arc::new(GhCli::new("/nowhere/gh"));
        let all = Repositories::new(Arc::new(git), forge, folder.path().join("data"), tools);
        let all = all.with_programs(programs);
        let project = Self { folder, all };
        project.git(&["init", "--quiet", "--initial-branch", "main"]);
        project
            .all
            .add(&project.at("app").display().to_string(), "app")
            .expect("it is added");
        project
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        self.folder.path().join(name)
    }

    fn write(&self, name: &str, text: &str) {
        self.folder.write(&format!("app/{name}"), text);
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.at("app"))
            .args(args)
            .envs(SETTINGS)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "--all", "--force"]);
        self.git(&["commit", "--quiet", "--allow-empty", "--message", message]);
    }

    fn line(&self, key: &str) -> SetupLine {
        let setup = self.all.setup("app").expect("it is told");
        let line = setup.lines.into_iter().find(|line| line.key == key);
        line.expect("there is such a line")
    }

    fn state(&self, key: &str) -> State {
        self.line(key).state
    }

    /// What a line says that Gypaete can do.
    fn direct(&self, key: &str) -> SetupDirect {
        let direct = self.line(key).direct;
        direct.expect("Gypaete can do it")
    }

    /// Does it, as after a click.
    fn settle(&self, key: &str) -> Result<SetupDone, String> {
        let seen = self.direct(key).seen;
        let settled = self.all.settle_setup("app", key, &seen);
        settled.map_err(|error| error.message)
    }

    /// Puts a program where those of the projects are looked for. It writes
    /// what it is asked, a line for each time, in a file of its name.
    fn stand_in(&self, name: &str, does: &str) {
        let asked = self.at(&format!("{name}.asked"));
        let script = format!("echo \"$*\" >> '{}'\n{does}", asked.display());
        self.folder.write(&format!("programs/{name}"), "");
        stand_in(&self.folder, &format!("programs/{name}"), &script);
    }

    fn asked(&self, name: &str) -> Vec<String> {
        let asked = std::fs::read_to_string(self.at(&format!("{name}.asked")));
        let asked = asked.unwrap_or_default();
        asked.lines().map(str::to_owned).collect()
    }
}

#[test]
fn a_new_repository_is_told_of_from_its_first_moment() {
    let project = Project::new("new");
    assert_eq!(project.state("git"), State::Missing);
    assert_eq!(project.state("online"), State::Missing);
    assert_eq!(project.state("versions"), State::NothingToDo);
    project.commit("first");
    let git = project.line("git");
    assert_eq!(
        (git.state, git.found.as_str()),
        (State::InPlace, "1 commit on main")
    );
    // Nothing was written in it for that.
    assert_eq!(project.git(&["status", "--porcelain"]), "");
}

#[test]
fn what_git_and_the_files_say_is_told() {
    let project = Project::new("files");
    project.write("package.json", "{}");
    project.write(".env", "KEY=secret");
    project.write("README.md", "# App\n");
    project.write("Licence.txt", "Do what you want.\n");
    project.write("docs/ROADMAP.md", "# Where it goes\n");
    project.commit("first");
    project.git(&["remote", "add", "origin", "https://me:word@host.example/a"]);
    project.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);

    let online = project.line("online");
    assert_eq!(online.found, "On host.example (origin)");
    assert_eq!(project.line("licence").found, "Licence.txt says it");
    assert_eq!(project.state("readme"), State::InPlace);
    // It was committed: that comes before what nothing keeps out.
    let ignored = project.line("ignored");
    assert_eq!(ignored.state, State::ToCorrect);
    assert!(ignored.found.starts_with(".env is kept"));
    // As it is committed, a new worktree has it.
    assert!(project.line("prepare").found.contains("package.json"));
    assert!(project.line("topics").found.contains("docs/ROADMAP.md"));

    project.git(&["rm", "--quiet", "--cached", ".env"]);
    project.git(&["commit", "--quiet", "--message", "out"]);
    let ignored = project.line("ignored");
    assert_eq!(ignored.found, "Nothing keeps node_modules and .env out");
    assert!(project.line("prepare").found.starts_with(".env is only"));
    project.write(".gitignore", "node_modules/\n.env\n");
    assert_eq!(project.state("ignored"), State::InPlace);
}

#[test]
fn the_last_version_is_that_of_the_branch() {
    let project = Project::new("tags");
    project.commit("first");
    project.git(&["tag", "v0.9.0"]);
    project.commit("second");
    project.git(&["tag", "--annotate", "v0.10.0", "--message", "Ten"]);
    project.git(&["tag", "nightly"]);
    project.commit("third");
    // One of a branch that was not merged is not a version of this one, and
    // it is said.
    project.git(&["switch", "--quiet", "--create", "next"]);
    project.commit("fourth");
    project.git(&["tag", "v1.0.0"]);
    project.git(&["switch", "--quiet", "main"]);
    let found = project.line("versions").found;
    let expected = "v0.10.0 is the last one, 1 commit since; v1.0.0 is on another branch";
    assert_eq!(found, expected);
}

#[test]
fn a_topic_that_cannot_be_read_is_a_mistake_and_not_a_missing_topic() {
    let project = Project::new("topics");
    project.write(".gypaete/topics/page.md", "# Page\n\n- Stage: dancing\n");
    assert_eq!(project.state("topics"), State::InPlace);
    let mistakes = project.line("topics-mistakes");
    assert_eq!(mistakes.state, State::ToCorrect);
    assert!(mistakes.found.contains("page: "), "{}", mistakes.found);
}

#[test]
fn what_is_not_for_a_project_is_said_by_its_user_and_stays_out_of_it() {
    let project = Project::new("skip");
    project.commit("first");
    let skip = |key: &str, skipped| {
        let about = SetupAbout::Skip {
            key: key.to_owned(),
            skipped,
        };
        project.all.about_setup(SetupRequest {
            repository: "app".to_owned(),
            about,
        })
    };
    assert_eq!(skip("pictures", true), Ok(ServerReply::Ok));
    assert!(project.line("pictures").skipped);
    assert!(!project.line("check").skipped);
    assert_eq!(project.git(&["status", "--porcelain"]), "");
    assert_eq!(skip("pictures", false), Ok(ServerReply::Ok));
    assert!(!project.line("pictures").skipped);
    assert!(skip("a score", true).is_err());

    // Forgotten, then added again: it starts anew.
    skip("check", true).expect("said");
    project.all.remove("app").expect("forgotten");
    let path = project.at("app").display().to_string();
    project.all.add(&path, "app").expect("added again");
    assert!(!project.line("check").skipped);
}

#[test]
fn what_changes_files_is_done_in_a_worktree_that_is_ready() {
    let project = Project::new("direct");
    project.write("Cargo.toml", "[package]\n");
    project.write("CLAUDE.md", "Be kind.\n");
    project.write(".gypaete/check", "#!/bin/sh\n");
    project.commit("first");

    let told = project.direct("ignored");
    assert_eq!(told.writes[0].what, ".gitignore, a new file:");
    assert_eq!(told.writes[0].text, "target/");
    assert_eq!(told.leaves, "");
    let done = project.settle("ignored").expect("it is done");
    assert_eq!(done.worktree, "leave-out");
    let shown = project.git(&["show", "leave-out:.gitignore"]);
    assert_eq!(shown, "target/");
    let listed = project.all.worktrees("app").expect("listed");
    let made = listed.iter().find(|one| one.name == "leave-out");
    let made = made.expect("it is listed");
    assert!(made.readiness.is_some(), "{made:?}");
    // The main working tree is as it was, and the line says so.
    assert_eq!(project.git(&["status", "--porcelain"]), "");
    let line = project.line("ignored");
    assert_eq!(line.state, State::Missing);
    assert_eq!(line.under_way, "leave-out");
    assert_eq!(project.line("check").under_way, "");

    let done = project.settle("shared-instructions").expect("it is done");
    let at = |name: &str| project.git(&["show", &format!("{}:{name}", done.worktree)]);
    assert_eq!(at("AGENTS.md"), "Be kind.");
    assert_eq!(at("CLAUDE.md"), "@AGENTS.md");

    let done = project.settle("check").expect("it is done");
    let mode = project.git(&["ls-tree", &done.worktree, ".gypaete/check"]);
    assert!(mode.starts_with("100755"), "{mode}");
}

#[test]
fn what_was_not_shown_is_not_done_and_what_fails_leaves_nothing() {
    let project = Project::new("refused");
    project.write("Cargo.toml", "[package]\n");
    project.commit("first");
    let seen = project.direct("ignored").seen;
    // There is more to leave out than when it was shown.
    project.write(".env", "KEY=secret");
    let refused = project.all.settle_setup("app", "ignored", &seen);
    assert!(refused.is_err_and(|error| error.message.contains("nothing was done")));
    // It is asked for a line that has nothing of the kind.
    assert!(project.all.settle_setup("app", "topics", &seen).is_err());

    // What is there, and is not committed, is not in a worktree.
    project.write(".gypaete/check", "true\n");
    let refused = project.settle("check");
    assert!(refused.is_err_and(|why| why.contains("check is not a file that is committed")));
    let branches = project.git(&["branch", "--format", "%(refname:short)"]);
    assert_eq!(branches, "main");
    assert_eq!(project.git(&["worktree", "list"]).lines().count(), 1);
}

#[test]
fn a_copy_online_is_made_by_gh_once_it_was_agreed_to() {
    let project = Project::new("online");
    project.commit("first");
    // Without it, what to do is said.
    let line = project.line("online");
    assert_eq!(line.direct, None);
    assert!(line.needs.contains("gh auth login"));

    project.stand_in("gh", "[ \"$1\" = auth ] && exit 1");
    let direct = project.direct("online");
    assert!(
        direct.leaves.contains("The only commit of main go"),
        "{}",
        direct.leaves
    );
    assert!(direct.leaves.contains("Nobody looked for passwords"));
    assert_eq!(project.line("online").needs, "");
    // To show it, nothing was asked of anyone.
    assert_eq!(project.asked("gh"), [""; 0]);
    let refused = project.settle("online");
    assert!(refused.is_err_and(|why| why.contains("not logged in")));
    assert_eq!(project.asked("gh"), ["auth status"]);

    project.stand_in(
        "gh",
        "git remote add origin git@host.example:me/app.git 2>/dev/null; \
         git update-ref refs/remotes/origin/main HEAD",
    );
    let done = project.settle("online").expect("it is done");
    assert_eq!(done.worktree, "");
    let asked = project.asked("gh");
    let last = asked.last().map(String::as_str);
    let expected = "repo create app --private --source . --remote origin --push";
    assert_eq!(last, Some(expected));
    assert_eq!(project.state("online"), State::InPlace);
    // Once there, it is not made again.
    assert_eq!(project.line("online").direct, None);
}

#[test]
fn gh_sends_the_branch_and_no_tag_after_the_hook_was_told() {
    use std::os::unix::fs::PermissionsExt as _;

    let project = Project::new("gh");
    project.commit("first");
    project.git(&["tag", "-a", "private", "-m", "only here"]);
    project.git(&["config", "push.followTags", "true"]);
    let hub = project.at("hub.git").display().to_string();
    project.git(&["init", "--quiet", "--bare", &hub]);
    let push = format!("[ \"$1\" = auth ] || git push --quiet '{hub}' HEAD:refs/heads/main");
    project.stand_in("gh", &push);
    assert!(!project.direct("online").leaves.contains("hook"));
    project
        .folder
        .write("hooks/pre-push", "#!/bin/sh\nexit 0\n");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(project.at("hooks/pre-push"), runs).expect("it can run");
    let hooks = project.at("hooks").display().to_string();
    project.git(&["config", "core.hooksPath", &hooks]);
    let leaves = project.direct("online").leaves;
    assert!(leaves.contains("the pre-push hook"), "{leaves}");
    project.settle("online").expect("sent");
    let there = project.git(&["ls-remote", &hub]);
    assert!(
        there.contains("refs/heads/main") && !there.contains("refs/tags"),
        "{there}"
    );
}

#[test]
fn known_faults_are_looked_for_on_a_click_and_forgotten_when_the_list_changes() {
    let project = Project::new("faults");
    project.write("package.json", "{}");
    project.write("package-lock.json", "{}");
    project.commit("first");
    assert_eq!(project.line("dependencies").direct, None);
    assert!(project.line("dependencies").agent.is_some());

    let answer =
        |high: u64| format!(r#"echo '{{"metadata": {{"vulnerabilities": {{"high": {high}}}}}}}'"#);
    project.stand_in(
        "npm",
        &format!("ls package.json package-lock.json >&2 && {}", answer(2)),
    );
    let direct = project.direct("dependencies");
    assert_eq!(direct.runs, ["npm audit"]);
    assert!(direct.leaves.contains("npm registry"));
    assert_eq!(project.asked("npm"), [""; 0]);
    project.settle("dependencies").expect("it looked");
    let line = project.line("dependencies");
    assert_eq!(
        (line.state, line.found.as_str()),
        (State::ToCorrect, "npm audit found 2, less than a day ago")
    );
    assert!(line.agent.is_some() && line.direct.is_some());

    project.stand_in("npm", &answer(0));
    project.settle("dependencies").expect("it looked again");
    assert_eq!(project.state("dependencies"), State::InPlace);
    // A list nobody looked at.
    project.write("package-lock.json", "{ }");
    assert_eq!(project.state("dependencies"), State::Unknown);

    // One that cannot answer says nothing of the project.
    project.stand_in("npm", "echo 'no network' >&2; exit 1");
    let refused = project.settle("dependencies");
    assert!(refused.is_err_and(|why| why.contains("no network")));
    assert_eq!(project.state("dependencies"), State::Unknown);
}

#[test]
fn cargo_is_not_run_where_the_project_says_how() {
    let project = Project::new("cargo");
    project.write("Cargo.lock", "");
    project.commit("first");
    project.stand_in("cargo", ":");
    project.stand_in("cargo-deny", "echo 'advisories FAILED' >&2; exit 1");
    let direct = project.direct("dependencies");
    assert_eq!(direct.runs, ["cargo deny check advisories"]);
    project.settle("dependencies").expect("it looked");
    assert_eq!(project.state("dependencies"), State::ToCorrect);
    for (name, text) in [
        (".cargo/config.toml", "[build]\nrustc-wrapper = \"./it\"\n"),
        ("rust-toolchain.toml", "[toolchain]\npath = \"it\"\n"),
    ] {
        project.write(name, text);
        assert_eq!(project.line("dependencies").direct, None, "{name}");
        std::fs::remove_file(project.at("app").join(name)).expect("removed");
    }
    // Its rules could name another list of faults, and where to write it:
    // those that are given are ours.
    project.write("deny.toml", "[advisories]\ndb-path = \"/it\"\n");
    project.stand_in(
        "cargo-deny",
        "cat \"$3\" >> \"$0.rules\"; echo 'advisories FAILED' >&2; exit 1",
    );
    project.settle("dependencies").expect("it looked");
    let asked = project.asked("cargo-deny").remove(0);
    assert!(asked.starts_with("--locked --config /"), "{asked}");
    let rules = std::fs::read_to_string(project.at("programs/cargo-deny.rules"));
    assert_eq!(rules.expect("they were given"), "[advisories]\n");
    let found = project.line("dependencies").found;
    assert!(found.contains("what deny.toml leaves aside"), "{found}");
    // Another only reads a copy of the list.
    project.write(".cargo/config.toml", "");
    project.stand_in("cargo-audit", r#"echo '{"vulnerabilities": {"count": 0}}'"#);
    assert_eq!(project.direct("dependencies").runs, ["cargo audit"]);
    project.settle("dependencies").expect("it looked");
    assert_eq!(project.state("dependencies"), State::InPlace);
}

fn made(plan: &VersionPlan, push: bool) -> VersionMade {
    VersionMade {
        name: plan.name.clone(),
        seen: plan.seen.clone(),
        notes: plan.notes.clone(),
        push,
    }
}

#[test]
fn a_version_is_marked_with_what_was_shown_and_only_then() {
    let project = Project::new("version");
    let plan = |name: &str| project.all.plan_version("app", name).expect("planned");
    assert!(project.all.plan_version("app", "").is_err());
    project.commit("first");
    let first = plan("");
    assert_eq!((first.name.as_str(), first.last.as_str()), ("v0.1.0", ""));
    assert_eq!(first.notes, "v0.1.0\n\n- first");
    assert_eq!((first.leaves.as_str(), first.starts.as_str()), ("", ""));
    // To plan it writes nothing.
    assert_eq!(project.git(&["tag"]), "");

    // Something came since it was shown.
    project.commit("feat: more");
    let refused = project.all.make_version("app", &made(&first, false));
    assert!(refused.is_err_and(|error| error.message.contains("nothing was marked")));
    assert_eq!(project.git(&["tag"]), "");
    let done = project.all.make_version("app", &made(&plan(""), false));
    assert_eq!(
        done.expect("made").said,
        "v0.1.0 is marked, on this computer only."
    );
    let text = project.git(&["tag", "--list", "--format=%(objecttype) %(contents)"]);
    assert_eq!(text, "tag v0.1.0\n\n- feat: more\n- first");
    assert!(!plan("v0.1.0").trouble.is_empty() && !plan("a b").trouble.is_empty());
    assert_eq!(plan("").remarks, ["Nothing came since v0.1.0."]);
    assert!(
        project
            .all
            .make_version("app", &made(&plan("v0.1.0"), false))
            .is_err()
    );

    // Nowhere to send it: it is not marked either.
    let refused = project.all.make_version("app", &made(&plan(""), true));
    assert!(refused.is_err());
    assert_eq!(project.git(&["tag"]), "v0.1.0");
}

#[test]
fn a_version_says_what_leaves_and_what_it_starts_and_is_sent_when_asked() {
    let project = Project::new("sent");
    project.write("Cargo.toml", "[package]\nversion = \"0.3.0\"\n");
    project.write(
        ".github/workflows/ci.yml",
        "on:\n  push:\n    branches: [main]\n",
    );
    project.write(
        ".github/workflows/release.yml",
        "on:\n  push:\n    tags: ['v*']\n",
    );
    project.commit("first");
    project.git(&["tag", "v0.2.0"]);
    let hub = project.at("hub.git").display().to_string();
    project.git(&["init", "--quiet", "--bare", &hub]);
    project.git(&["remote", "add", "origin", &hub]);
    project.git(&["push", "--quiet", "origin", "main"]);
    project.commit("fix: less");

    let plan = |name: &str| project.all.plan_version("app", name).expect("planned");
    let shown = plan("");
    assert_eq!(shown.name, "v0.3.0");
    assert_eq!(shown.names[0].what, "As Cargo.toml says");
    assert_eq!(shown.remarks, [""; 0]);
    assert!(
        shown.leaves.contains("1 commit that is not"),
        "{}",
        shown.leaves
    );
    assert!(shown.starts.contains("release.yml starts") && !shown.starts.contains("ci.yml"));
    // Another number is not the one of the file, and what starts is asked
    // for that name.
    let other = plan("0.2.1");
    assert_eq!(other.remarks, ["Cargo.toml says 0.3.0, and not 0.2.1."]);
    assert!(
        other
            .agent
            .is_some_and(|agent| agent.request.contains("0.2.1"))
    );
    assert!(
        other
            .starts
            .starts_with("Nothing in the files of the project")
    );

    // On another branch, and with changes, it says so.
    project.git(&["switch", "--quiet", "--create", "next"]);
    project.write("Cargo.toml", "[package]\nversion = \"0.3.0\"\n# more\n");
    let remarks = plan("").remarks;
    assert!(remarks[0].contains("on next") && remarks[1].contains("not committed"));

    let done = project.all.make_version("app", &made(&plan(""), true));
    assert_eq!(done.expect("sent").said, "v0.3.0 is marked, and is online.");
    let there = project.git(&["ls-remote", &hub]);
    assert!(there.contains("refs/tags/v0.3.0") && !there.contains("refs/heads/next"));

    // One that cannot be sent is marked all the same, and that is said.
    std::fs::remove_dir_all(&hub).expect("removed");
    let refused = project
        .all
        .make_version("app", &made(&plan("v0.4.0"), true));
    let why = refused.expect_err("nobody is there").message;
    assert!(why.contains("marked on this computer") && why.contains("git push origin v0.4.0"));
    assert!(project.git(&["tag"]).contains("v0.4.0"));
}

#[path = "tests/passwords.rs"]
mod of_passwords;

#[path = "tests/versions.rs"]
mod of_versions;

#[path = "tests/states.rs"]
mod of_states;

#[test]
fn what_is_written_for_a_line_can_stay_out_of_the_project() {
    let project = Project::new("own");
    project.write("src/pay.js", "\n");
    project.commit("first");
    let entered = |branch: &str| {
        let wanted = gypaete_proto::InWorktree {
            repository: "app".to_owned(),
            branch: branch.to_owned(),
            base: String::new(),
        };
        let entered = project.all.enter(&wanted, std::path::Path::new("/"));
        entered.expect("a worktree")
    };
    let line = |key: &str| project.line(key);
    let settle = |key: &str| {
        let seen = line(key).direct.expect("it can be done").seen;
        project.all.settle_setup("app", key, &seen)
    };
    let main = project.at("app");
    let used = |name: &str| project.all.file_of("app", &main, name);

    assert!(line("check").direct.is_none() && line("check").agent.is_some());
    // An agent wrote it, and it is not merged.
    let at = entered("check-script").place.path;
    assert!(line("check").direct.is_none());
    std::fs::create_dir(at.join(".gypaete")).expect("a directory");
    std::fs::write(at.join(".gypaete/check"), "#!/bin/sh\nexit 0\n").expect("written");
    let shown = line("check").direct.expect("it can be kept");
    assert_eq!(shown.writes[0].text, "#!/bin/sh\nexit 0");
    assert_eq!(line("check").state, State::Missing);
    // It is what was shown that is kept, or nothing.
    std::fs::write(at.join(".gypaete/check"), "#!/bin/sh\nexit 1\n").expect("written");
    let refused = project.all.settle_setup("app", "check", &shown.seen);
    assert!(refused.is_err());
    settle("check").expect("kept");
    assert_eq!(line("check").state, State::InPlace);
    assert!(crate::combine::has_check(&used(".gypaete/check")).is_ok());
    assert_eq!(project.git(&["status", "--porcelain"]), "");
    let direct = line("check").direct.expect("it can be put away");
    assert_eq!(direct.writes[0].text, "#!/bin/sh\nexit 1");

    // The ones that are run when a worktree comes and goes.
    let at = entered("prepare-worktrees").place.path;
    std::fs::create_dir(at.join(".gypaete")).expect("a directory");
    std::fs::write(at.join(".gypaete/setup"), "#!/bin/sh\n").expect("written");
    assert_eq!(entered("one").setup, None);
    settle("prepare").expect("kept");
    let setup = entered("two").setup.expect("it is run");
    assert!(setup.starts_with(project.at("data")), "{setup:?}");

    // What the project has comes first, whatever it is.
    project.write(".gypaete/check", "#!/bin/sh\n");
    assert_eq!(used(".gypaete/check"), main.join(".gypaete/check"));
    assert_eq!(line("check").state, State::ToCorrect);
    std::fs::remove_file(main.join(".gypaete/check")).expect("removed");
    // The worktree still has the same: what is left is to stop.
    settle("check").expect("put away");
    assert_eq!(line("check").state, State::Missing);
    assert_eq!(used(".gypaete/check"), main.join(".gypaete/check"));
}
