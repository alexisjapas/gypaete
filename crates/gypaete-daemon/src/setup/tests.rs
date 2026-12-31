//! What is told of repositories that git made, as the page asks for it.

use std::process::Command;
use std::sync::Arc;

use gypaete_git::GitCli;
use gypaete_proto::{SetupLine, SetupState as State};

use super::look::tests::Folder;
use super::*;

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
        let folder = Folder::new(name);
        std::fs::create_dir(folder.path().join("app")).expect("a directory");
        let git = SETTINGS
            .into_iter()
            .fold(GitCli::default(), |git, (name, value)| git.env(name, value));
        let all = Repositories::new(Arc::new(git), folder.path().join("data"));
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
    // One of a branch that was not merged is not a version of this one.
    project.git(&["switch", "--quiet", "--create", "next"]);
    project.commit("fourth");
    project.git(&["tag", "v1.0.0"]);
    project.git(&["switch", "--quiet", "main"]);
    let found = project.line("versions").found;
    assert_eq!(found, "v0.10.0 is the last one, 1 commit since");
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
