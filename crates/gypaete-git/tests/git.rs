//! `GitCli` against the real `git`, on repositories made for the test.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use gypaete_git::{
    Added, Against, Change, Changes, Checkout, Combined, Extent, Git, GitCli, GitError, LineKind,
    Lines, MergeCommit, Part, Published, Source, Tagging, Worktree, serve_branch,
};

/// A directory that goes away with the test, holding one repository with
/// one commit on `main`.
struct Fixture {
    root: PathBuf,
    git: GitCli,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "gypaete-git-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("repo")).expect("create the repository's directory");
        // Git names worktrees by their real path.
        let root = root.canonicalize().expect("a real path");
        let fixture = Self {
            git: GitCli::default()
                // Not the configuration of whoever runs the tests: it could
                // sign commits, run hooks or rename the first branch.
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                // Nor a repository the temporary directory would be in.
                .env("GIT_CEILING_DIRECTORIES", &root),
            root,
        };
        fixture.run(&["init", "--quiet", "--initial-branch", "main"]);
        std::fs::write(fixture.repo().join("README"), "one\n").expect("write a file");
        fixture.run(&["add", "README"]);
        fixture.commit("first");
        fixture
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    /// Runs git in the repository, and returns what it printed.
    fn run(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.repo())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn commit(&self, message: &str) {
        self.run(&["commit", "--quiet", "--allow-empty", "--message", message]);
    }

    fn worktrees(&self) -> Vec<Worktree> {
        self.git
            .worktrees(&self.repo())
            .expect("list the worktrees")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn paths(worktrees: &[Worktree]) -> Vec<&Path> {
    worktrees
        .iter()
        .map(|worktree| worktree.path.as_path())
        .collect()
}

#[test]
fn the_worktrees_of_a_repository_are_listed_from_anywhere_in_it() {
    let fixture = Fixture::new();
    let head = fixture.run(&["rev-parse", "HEAD"]);
    let expected = Worktree {
        path: fixture.repo(),
        head,
        branch: Some("main".to_owned()),
        bare: false,
        locked: false,
        prunable: false,
    };
    assert_eq!(fixture.worktrees(), std::slice::from_ref(&expected));

    let inside = fixture.repo().join("some/where");
    std::fs::create_dir_all(&inside).expect("create a directory");
    assert_eq!(
        fixture.git.worktrees(&inside).expect("list from inside"),
        std::slice::from_ref(&expected)
    );

    // From a linked worktree too, and the main one still comes first.
    let linked = fixture.root.join("linked");
    fixture
        .git
        .add_worktree(
            &fixture.repo(),
            &linked,
            Checkout::NewBranch {
                name: "topic",
                base: None,
            },
        )
        .expect("add a worktree");
    let listed = fixture
        .git
        .worktrees(&linked)
        .expect("list from a worktree");
    assert_eq!(paths(&listed), [fixture.repo(), linked]);
    assert_eq!(listed[0], expected);
}

#[test]
fn a_worktree_is_added_on_a_new_branch_then_removed() {
    let fixture = Fixture::new();
    let path = fixture.root.join("trees").join("fix scroll");
    assert!(
        !fixture
            .git
            .has_branch(&fixture.repo(), "feat/scroll")
            .expect("ask")
    );

    fixture
        .git
        .add_worktree(
            &fixture.repo(),
            &path,
            Checkout::NewBranch {
                name: "feat/scroll",
                base: None,
            },
        )
        .expect("add a worktree");

    let listed = fixture.worktrees();
    assert_eq!(paths(&listed), [fixture.repo(), path.clone()]);
    assert_eq!(listed[1].branch.as_deref(), Some("feat/scroll"));
    assert_eq!(listed[1].head, listed[0].head);
    assert!(
        fixture
            .git
            .has_branch(&fixture.repo(), "feat/scroll")
            .expect("ask")
    );
    assert_eq!(
        std::fs::read_to_string(path.join("README")).expect("the file is checked out"),
        "one\n"
    );

    fixture
        .git
        .remove_worktree(&fixture.repo(), &path, false)
        .expect("remove the worktree");
    assert_eq!(paths(&fixture.worktrees()), [fixture.repo()]);
    assert!(!path.exists());
    // Its branch stays: what was committed on it is not lost.
    assert!(
        fixture
            .git
            .has_branch(&fixture.repo(), "feat/scroll")
            .expect("ask")
    );
}

#[test]
fn a_branch_is_deleted_only_once_it_is_merged() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let has = |name: &str| fixture.git.has_branch(&repo, name).expect("ask");
    fixture.run(&["branch", "merged"]);
    fixture.run(&["switch", "--quiet", "--create", "ahead"]);
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    fixture.run(&commit);
    fixture.run(&["switch", "--quiet", "main"]);

    fixture
        .git
        .delete_branch(&repo, "merged")
        .expect("it is deleted");
    assert!(!has("merged"));
    for kept in ["ahead", "main"] {
        let refused = fixture.git.delete_branch(&repo, kept);
        assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
        assert!(has(kept));
    }
}

#[test]
fn a_new_branch_starts_where_it_is_told() {
    let fixture = Fixture::new();
    let first = fixture.run(&["rev-parse", "HEAD"]);
    fixture.commit("second");
    let path = fixture.root.join("earlier");

    fixture
        .git
        .add_worktree(
            &fixture.repo(),
            &path,
            Checkout::NewBranch {
                name: "earlier",
                base: Some("HEAD~1"),
            },
        )
        .expect("add a worktree");

    let listed = fixture.worktrees();
    assert_eq!(listed[1].head, first);
    assert_ne!(listed[0].head, first);
}

#[test]
fn a_branch_that_exists_is_checked_out_as_it_is() {
    let fixture = Fixture::new();
    fixture.run(&["branch", "topic"]);
    fixture.commit("second");
    let path = fixture.root.join("topic");

    fixture
        .git
        .add_worktree(&fixture.repo(), &path, Checkout::Branch("topic"))
        .expect("add a worktree");

    let listed = fixture.worktrees();
    assert_eq!(listed[1].branch.as_deref(), Some("topic"));
    assert_eq!(listed[1].head, fixture.run(&["rev-parse", "topic"]));
}

#[test]
fn git_says_why_it_refuses() {
    let fixture = Fixture::new();
    let path = fixture.root.join("tree");

    // A branch has one worktree at most, and `main` has the main one.
    let refused = fixture
        .git
        .add_worktree(&fixture.repo(), &path, Checkout::Branch("main"));
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");

    // A commit that does not exist.
    let refused = fixture.git.add_worktree(
        &fixture.repo(),
        &path,
        Checkout::NewBranch {
            name: "topic",
            base: Some("nowhere"),
        },
    );
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
    // A commit written like an option is not taken for one.
    let refused = fixture.git.add_worktree(
        &fixture.repo(),
        &path,
        Checkout::NewBranch {
            name: "topic",
            base: Some("--force"),
        },
    );
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
    assert_eq!(paths(&fixture.worktrees()), [fixture.repo()]);
}

#[test]
fn a_worktree_that_holds_work_is_only_removed_when_forced() {
    let fixture = Fixture::new();
    let path = fixture.root.join("tree");
    fixture
        .git
        .add_worktree(
            &fixture.repo(),
            &path,
            Checkout::NewBranch {
                name: "topic",
                base: None,
            },
        )
        .expect("add a worktree");
    std::fs::write(path.join("notes"), "not committed\n").expect("write a file");

    let refused = fixture.git.remove_worktree(&fixture.repo(), &path, false);
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
    assert!(path.join("notes").exists());
    assert_eq!(fixture.worktrees().len(), 2);

    fixture
        .git
        .remove_worktree(&fixture.repo(), &path, true)
        .expect("remove the worktree");
    assert!(!path.exists());
    assert_eq!(fixture.worktrees().len(), 1);
}

#[test]
fn what_is_not_a_repository_is_said_so() {
    let fixture = Fixture::new();
    let outside = fixture.root.join("outside");
    std::fs::create_dir_all(&outside).expect("create a directory");

    for directory in [outside, fixture.root.join("missing")] {
        let listed = fixture.git.worktrees(&directory);
        match listed {
            Err(GitError::NotARepository {
                directory: named,
                said,
            }) => {
                assert_eq!(named, directory);
                assert!(!said.is_empty());
            }
            other => panic!("{}: {other:?}", directory.display()),
        }
    }
}

#[test]
fn the_names_a_branch_can_have_are_those_git_accepts() {
    let fixture = Fixture::new();
    for name in ["main", "feat/scroll", "fix-123", "été", "v1.2"] {
        assert!(fixture.git.is_branch_name(name).expect("ask"), "{name:?}");
    }
    for name in [
        "", "-b", "--force", "a b", "a..b", "x.lock", "/x", "x/", "a~1", "HEAD", "@{-1}",
    ] {
        assert!(!fixture.git.is_branch_name(name).expect("ask"), "{name:?}");
    }
}

#[test]
fn a_branch_is_renamed_under_the_worktree_that_has_it() {
    let fixture = Fixture::new();
    let path = fixture.root.join("topic");
    fixture
        .git
        .add_worktree(
            &fixture.repo(),
            &path,
            Checkout::NewBranch {
                name: "topic",
                base: None,
            },
        )
        .expect("add a worktree");

    fixture
        .git
        .rename_branch(&fixture.repo(), "topic", "fix/scroll")
        .expect("rename the branch");
    let listed = fixture.worktrees();
    assert_eq!(listed[1].path, path);
    assert_eq!(listed[1].branch.as_deref(), Some("fix/scroll"));
    assert!(
        !fixture
            .git
            .has_branch(&fixture.repo(), "topic")
            .expect("ask for the branch")
    );

    // A name that is taken is refused, and nothing changes.
    let refused = fixture
        .git
        .rename_branch(&fixture.repo(), "fix/scroll", "main")
        .expect_err("the name is taken");
    assert!(matches!(refused, GitError::Refused(_)), "{refused:?}");
    assert_eq!(fixture.worktrees()[1].branch.as_deref(), Some("fix/scroll"));
}

#[test]
fn work_that_is_not_committed_is_seen() {
    let fixture = Fixture::new();
    let changed = || {
        fixture
            .git
            .has_changes(&fixture.repo())
            .expect("ask for the changes")
    };
    assert!(!changed());
    // A file git does not track is work too, and one it ignores is not.
    std::fs::write(fixture.repo().join("notes"), "two\n").expect("write a file");
    assert!(changed());
    std::fs::write(fixture.repo().join(".git/info/exclude"), "notes\n").expect("write a file");
    assert!(!changed());
    std::fs::write(fixture.repo().join("README"), "two\n").expect("write a file");
    assert!(changed());
}

#[test]
fn the_files_that_are_named_are_committed_and_nothing_else() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    fixture.run(&["config", "user.name", "Test"]);
    fixture.run(&["config", "user.email", "test@example.invalid"]);
    let write = |path: &str, text: &str| std::fs::write(repo.join(path), text).expect("write");
    write("gone", "gone\n");
    write("old", "moved\n");
    write("kept", "kept\n");
    fixture.run(&["add", "gone", "old", "kept"]);
    fixture.commit("second");

    // Changed, new, deleted, renamed, one whose name would be a pattern,
    // and one put in the index by other means, which is not named.
    write("README", "two\n");
    write("new", "new\n");
    write("*", "star\n");
    std::fs::remove_file(repo.join("gone")).expect("delete");
    fixture.run(&["mv", "old", "moved"]);
    write("kept", "staged\n");
    fixture.run(&["add", "kept"]);
    write("left", "not named\n");

    let named = ["README", "new", "*", "gone", "old", "moved"].map(Path::new);
    fixture
        .git
        .commit(&repo, &named, "what was left\n\nwith more lines")
        .expect("the files are committed");
    let message = fixture.run(&["log", "-1", "--format=%B"]);
    assert_eq!(message, "what was left\n\nwith more lines");
    let committed = fixture.run(&["show", "--name-status", "--no-renames", "--format=", "HEAD"]);
    let mut committed: Vec<&str> = committed.lines().collect();
    committed.sort_unstable();
    assert_eq!(
        committed,
        [
            "A\t*",
            "A\tmoved",
            "A\tnew",
            "D\tgone",
            "D\told",
            "M\tREADME"
        ]
    );
    // What was not named is as it was.
    assert_eq!(fixture.run(&["status", "--porcelain"]), "M  kept\n?? left");

    // Nothing to commit is refused, with git's words.
    let refused = fixture.git.commit(&repo, &[Path::new("README")], "again");
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
}

#[test]
fn what_a_branch_has_that_another_lacks_is_counted() {
    let fixture = Fixture::new();
    let head = |name: &str| fixture.run(&["rev-parse", name]);
    let missing = |base: &str, commit: &str| {
        fixture
            .git
            .commits_missing_from(&fixture.repo(), base, commit)
    };
    fixture.run(&["checkout", "--quiet", "-b", "work"]);
    assert_eq!(missing(&head("main"), &head("work")).expect("a count"), 0);
    fixture.commit("second");
    fixture.commit("third");
    assert_eq!(missing(&head("main"), &head("work")).expect("a count"), 2);
    // What `main` has besides is not counted.
    fixture.run(&["checkout", "--quiet", "main"]);
    fixture.commit("elsewhere");
    assert_eq!(missing(&head("main"), &head("work")).expect("a count"), 2);
    fixture.run(&["merge", "--quiet", "--message", "merge", "work"]);
    assert_eq!(missing(&head("main"), &head("work")).expect("a count"), 0);

    assert!(matches!(
        missing("--all", "nothing"),
        Err(GitError::Refused(_))
    ));
}

#[test]
fn the_messages_of_the_commits_of_a_branch_are_read_without_its_merges() {
    let fixture = Fixture::new();
    let head = |name: &str| fixture.run(&["rev-parse", name]);
    let messages = |commit: &str, not: &[&str]| {
        fixture
            .git
            .commit_messages(&fixture.repo(), commit, not)
            .expect("the messages")
    };
    fixture.run(&["checkout", "--quiet", "-b", "work"]);
    fixture.commit("Scroll with the wheel\n\nAnd the touchpad.");
    fixture.run(&["checkout", "--quiet", "main"]);
    fixture.commit("elsewhere");
    fixture.run(&["checkout", "--quiet", "work"]);
    fixture.run(&["merge", "--quiet", "--no-edit", "main"]);
    fixture.commit("Both ways");
    // The newest first; what came from main is not the branch's.
    assert_eq!(
        messages(&head("work"), &[&head("main")]),
        ["Both ways", "Scroll with the wheel\n\nAnd the touchpad."]
    );
    assert!(messages(&head("main"), &[&head("work")]).is_empty());
    assert!(matches!(
        fixture.git.commit_messages(&fixture.repo(), "--all", &[]),
        Err(GitError::Refused(_))
    ));
}

#[test]
fn worktrees_are_found_again_after_their_repository_moved() {
    let fixture = Fixture::new();
    let add = |path: &Path, name: &str| {
        fixture
            .git
            .add_worktree(
                &fixture.repo(),
                path,
                Checkout::NewBranch { name, base: None },
            )
            .expect("add a worktree");
    };
    // One elsewhere, and one inside the repository, which goes with it.
    let elsewhere = fixture.root.join("elsewhere");
    add(&elsewhere, "elsewhere");
    add(&fixture.repo().join("inside"), "inside");
    let new = fixture.root.join("new");
    std::fs::rename(fixture.repo(), &new).expect("move the repository");
    assert!(fixture.git.has_changes(&elsewhere).is_err());

    let inside = new.join("inside");
    fixture
        .git
        .repair_worktrees(&new, std::slice::from_ref(&inside))
        .expect("repair the worktrees");
    let listed = fixture.git.worktrees(&new).expect("list the worktrees");
    let mut found = paths(&listed);
    found[1..].sort_unstable();
    assert_eq!(found, [new.as_path(), &elsewhere, &inside]);
    assert!(listed.iter().all(|worktree| !worktree.prunable));
    // Git works in each of them again.
    for worktree in [&elsewhere, &inside] {
        assert!(!fixture.git.has_changes(worktree).expect("ask in it"));
    }
}

#[test]
fn a_branch_is_brought_forward_or_left_as_it_is() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let head = |name: &str| fixture.run(&["rev-parse", name]);
    fixture.run(&["checkout", "--quiet", "-b", "work"]);
    std::fs::write(repo.join("new"), "of the work\n").expect("write a file");
    fixture.run(&["add", "new"]);
    fixture.commit("second");
    let work = head("work");
    fixture.run(&["checkout", "--quiet", "main"]);
    let main = head("main");

    // A file that is in the way is left as it is, whatever the
    // configuration of the user says.
    fixture.run(&["config", "merge.autoStash", "true"]);
    std::fs::write(repo.join("new"), "mine\n").expect("write a file");
    let refused = fixture.git.fast_forward(&repo, &work);
    assert!(
        matches!(&refused, Err(GitError::InTheWay { files, .. }) if files == &["new"]),
        "{refused:?}"
    );
    assert_eq!(head("main"), main);
    assert_eq!(
        std::fs::read_to_string(repo.join("new")).expect("read it"),
        "mine\n"
    );
    // One that is not in the way does not prevent anything.
    std::fs::rename(repo.join("new"), repo.join("other")).expect("move it");
    fixture.git.fast_forward(&repo, &work).expect("forward");
    assert_eq!(head("main"), work);
    assert_eq!(fixture.run(&["branch", "--show-current"]), "main");
    assert!(repo.join("new").exists() && repo.join("other").exists());

    // No commit is made: a branch that has others is not brought forward.
    fixture.run(&["checkout", "--quiet", "-b", "apart", &main]);
    fixture.commit("elsewhere");
    let apart = head("apart");
    assert!(matches!(
        fixture.git.fast_forward(&repo, &work),
        Err(GitError::Refused(_))
    ));
    assert_eq!(head("apart"), apart);
}

/// Git replaces them by itself, without a word, and they are nowhere else.
#[test]
fn files_that_git_ignores_are_not_replaced() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    std::fs::write(repo.join(".gitignore"), ".env\nout\n").expect("write a file");
    fixture.run(&["add", ".gitignore"]);
    fixture.commit("ignore");
    let main = fixture.run(&["rev-parse", "main"]);
    fixture.run(&["checkout", "--quiet", "-b", "work"]);
    std::fs::write(repo.join(".env"), "of the work\n").expect("write a file");
    std::fs::write(repo.join("out"), "of the work\n").expect("write a file");
    fixture.run(&["add", "--force", ".env", "out"]);
    fixture.commit("second");
    let work = fixture.run(&["rev-parse", "work"]);
    fixture.run(&["checkout", "--quiet", "main"]);

    // A file where the work has one, and a directory where it has a file.
    std::fs::write(repo.join(".env"), "mine\n").expect("write a file");
    std::fs::create_dir(repo.join("out")).expect("create a directory");
    std::fs::write(repo.join("out/log"), "mine\n").expect("write a file");
    let refused = fixture.git.fast_forward(&repo, &work);
    let Err(GitError::InTheWay { directory, files }) = &refused else {
        panic!("it was not refused for them: {refused:?}");
    };
    assert_eq!(directory, &repo);
    assert_eq!(files, &["out", ".env"]);
    assert_eq!(fixture.run(&["rev-parse", "main"]), main);
    for file in [".env", "out/log"] {
        let kept = std::fs::read_to_string(repo.join(file)).expect("read it");
        assert_eq!(kept, "mine\n");
    }

    std::fs::rename(repo.join(".env"), repo.join("mine")).expect("move it");
    std::fs::remove_dir_all(repo.join("out")).expect("delete it");
    fixture.git.fast_forward(&repo, &work).expect("forward");
    assert_eq!(fixture.run(&["rev-parse", "main"]), work);
}

const ALL: Part = Part {
    skip: 0,
    lines: 1000,
    bytes: 1 << 20,
    line_bytes: 1000,
};

/// What changed, each file on a line.
fn told(changes: &Changes) -> Vec<String> {
    let files = changes.files.iter().map(|change| {
        let extent = match change.extent {
            Extent::Lines { added, removed } => format!("+{added} -{removed}"),
            Extent::Binary => "binary".to_owned(),
            Extent::Large => "large".to_owned(),
        };
        let from = change.old_path.as_ref();
        let from = from.map_or(String::new(), |path| format!(" from {}", path.display()));
        let untracked = if change.untracked { " untracked" } else { "" };
        format!(
            "{:?} {}{from} {extent}{untracked}",
            change.kind,
            change.path.display()
        )
    });
    files.collect()
}

/// The lines of a file that changed, with the marks git gives them.
fn lines_of(lines: &Lines) -> Vec<String> {
    let lines = lines.lines.iter().map(|line| match line.kind {
        LineKind::Hunk => format!("@@ {} {}", line.old, line.new),
        LineKind::Context => format!("{} {}  {}", line.old, line.new, line.text),
        LineKind::Added => format!("{} +{}", line.new, line.text),
        LineKind::Removed => format!("{} -{}", line.old, line.text),
        LineKind::Note => format!("\\ {}", line.text),
    });
    lines.collect()
}

#[test]
fn what_a_branch_changed_is_told_from_where_it_left() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let write = |name: &str, content: &[u8]| {
        let path = repo.join(name);
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create it");
        std::fs::write(path, content).expect("write a file");
    };
    let numbers = |from: u32, to: u32| -> String { (from..to).map(|n| format!("{n}\n")).collect() };
    write("src/long", numbers(1, 40).as_bytes());
    write("src/moved here", numbers(1, 20).as_bytes());
    write("gone", b"one\ntwo\n");
    write("same", b"same\n");
    write("picture", b"\0\x01\x02");
    fixture.run(&["add", "."]);
    fixture.commit("files");
    // What the user configured for their eyes changes nothing.
    for (name, value) in [
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("color.ui", "always"),
        ("diff.context", "0"),
        ("diff.renames", "false"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.external", "false"),
        ("diff.submodule", "log"),
        ("diff.relative", "true"),
    ] {
        fixture.run(&["config", name, value]);
    }

    fixture.run(&["checkout", "--quiet", "-b", "fix"]);
    write(
        "src/long",
        numbers(1, 40).replace("\n20\n", "\ntwenty\n\n").as_bytes(),
    );
    write("src/moved there", numbers(1, 20).as_bytes());
    std::fs::remove_file(repo.join("src/moved here")).expect("remove it");
    std::fs::remove_file(repo.join("gone")).expect("remove it");
    write("picture", b"\0\x03\x04");
    write("-n *", b"no end");
    fixture.run(&["add", "--all"]);
    fixture.commit("work");
    let head = fixture.run(&["rev-parse", "HEAD"]);

    // The other branch goes on: that is not what this one changed.
    fixture.run(&["checkout", "--quiet", "main"]);
    write("same", b"other\n");
    fixture.run(&["commit", "--quiet", "--all", "--message", "elsewhere"]);
    let main = fixture.run(&["rev-parse", "HEAD"]);
    fixture.run(&["checkout", "--quiet", "fix"]);
    let ancestor = |one: &str, other: &str| fixture.git.common_ancestor(&repo, one, other);
    let base = ancestor(&main, &head)
        .expect("it is found")
        .expect("there is one");
    assert_eq!(base, fixture.run(&["rev-parse", "main~1"]));

    let committed = Against::Commit(&head);
    let changes = |from: &str, against| fixture.git.changes(&repo, from, against, 100);
    let work = changes(&base, committed).expect("the changes are listed");
    assert_eq!(
        told(&work),
        [
            "Added -n * +1 -0",
            "Deleted gone +0 -2",
            "Modified picture binary",
            "Modified src/long +2 -1",
            "Renamed src/moved there from src/moved here +0 -0",
        ]
    );
    assert_eq!(work.left_out, 0);
    let lines = |from: &str, against, file: &Change, part| {
        let lines = fixture.git.changed_lines(&repo, from, against, file, part);
        lines.expect("the lines are read")
    };
    let of = |index: usize| lines_of(&lines(&base, committed, &work.files[index], ALL));
    assert_eq!(
        of(0),
        ["@@ 0 1", "1 +no end", "\\ No newline at end of file"]
    );
    assert_eq!(of(1), ["@@ 1 0", "1 -one", "2 -two"]);
    assert_eq!(of(2), Vec::<String>::new());
    let of_long = [
        "@@ 17 17",
        "17 17  17",
        "18 18  18",
        "19 19  19",
        "20 -20",
        "20 +twenty",
        "21 +",
        "21 22  21",
        "22 23  22",
        "23 24  23",
    ];
    assert_eq!(of(3), of_long);
    assert_eq!(of(4), Vec::<String>::new());

    // Part by part.
    let first = Part { lines: 4, ..ALL };
    let start = lines(&base, committed, &work.files[3], first);
    assert!(start.more);
    assert_eq!(lines_of(&start), of_long[..4]);
    let rest = lines(&base, committed, &work.files[3], Part { skip: 4, ..ALL });
    assert!(!rest.more);
    assert_eq!(lines_of(&rest), of_long[4..]);

    // Nothing is on the disk that is not committed; then something is, of
    // which git was told or not.
    let uncommitted = || changes(&head, Against::WorkingTree).expect("the changes are listed");
    assert_eq!(uncommitted(), Changes::default());
    write("same", b"mine\n");
    fixture.run(&["add", "same"]);
    write("src/long", numbers(1, 41).as_bytes());
    write(".gitignore", b"built\n");
    write("built", b"ignored\n");
    write("notes/to do", b"one\n\ntwo");
    write("notes/data", b"\0\0");
    std::os::unix::fs::symlink("nowhere", repo.join("notes/link")).expect("make a link");
    let now = uncommitted();
    assert_eq!(
        told(&now),
        [
            "Added .gitignore +1 -0 untracked",
            "Added notes/data binary untracked",
            "Added notes/link +1 -0 untracked",
            "Added notes/to do +3 -0 untracked",
            "Modified same +1 -1",
            "Modified src/long +2 -2",
        ]
    );
    let of = |index: usize| lines_of(&lines(&head, Against::WorkingTree, &now.files[index], ALL));
    assert_eq!(of(1), Vec::<String>::new());
    assert_eq!(of(2), ["1 +nowhere"]);
    assert_eq!(of(3), ["1 +one", "2 +", "3 +two"]);
    assert_eq!(of(4), ["@@ 1 1", "1 -same", "1 +mine"]);

    // No more than asked for.
    let few = fixture.git.changes(&repo, &head, Against::WorkingTree, 2);
    let few = few.expect("the changes are listed");
    assert_eq!((few.files.len(), few.left_out), (2, 4));

    // Two histories that have nothing in common.
    fixture.run(&["checkout", "--quiet", "--orphan", "other"]);
    fixture.commit("another start");
    let other = fixture.run(&["rev-parse", "HEAD"]);
    assert_eq!(ancestor(&main, &other).expect("git answers"), None);
    assert!(matches!(
        ancestor(&main, "nothing"),
        Err(GitError::Refused(_))
    ));
}

#[test]
fn a_file_with_a_conflict_is_told_of_once() {
    let fixture = Fixture::new();
    let readme = fixture.repo().join("README");
    fixture.run(&["checkout", "--quiet", "-b", "fix"]);
    std::fs::write(&readme, "mine\n").expect("write a file");
    fixture.run(&["commit", "--quiet", "--all", "--message", "mine"]);
    fixture.run(&["checkout", "--quiet", "main"]);
    std::fs::write(&readme, "theirs\n").expect("write a file");
    fixture.run(&["commit", "--quiet", "--all", "--message", "theirs"]);
    let head = fixture.run(&["rev-parse", "HEAD"]);
    let merged = Command::new("git")
        .arg("-C")
        .arg(fixture.repo())
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["merge", "--quiet", "fix"])
        .output()
        .expect("run git");
    assert!(!merged.status.success());
    let against = Against::WorkingTree;
    let changes = fixture.git.changes(&fixture.repo(), &head, against, 100);
    let changes = changes.expect("the changes are listed");
    assert_eq!(told(&changes), ["Conflicted README +4 -0"]);
    let file = &changes.files[0];
    let lines = fixture
        .git
        .changed_lines(&fixture.repo(), &head, against, file, ALL)
        .expect("the lines are read");
    assert_eq!(lines.lines.len(), 6, "{:?}", lines_of(&lines));
}

#[test]
fn a_branch_is_pushed_to_its_remote_and_what_others_pushed_is_fetched() {
    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    let head = |name: &str| fixture.run(&["rev-parse", name]);
    let of = |name: &str| -> Published {
        let known = git.published(&repo).expect("the branches are listed");
        let mut known = known.into_iter().filter(|known| known.branch == name);
        known.next().expect("the branch is listed")
    };
    // Nowhere to go.
    assert_eq!(git.published(&repo).expect("git answers"), []);
    assert!(!git.fetch(&repo, false).expect("there is nothing to fetch"));

    let hub = fixture.root.join("hub.git");
    let hub_path = hub.to_str().expect("a readable path");
    fixture.run(&["init", "--quiet", "--bare", hub_path]);
    fixture.run(&["remote", "add", "origin", hub_path]);
    let main = of("main");
    assert_eq!((main.remote.as_str(), &main.commit), ("origin", &None));
    assert!(!main.follows);

    // Only the branch that is asked for, which follows it from then on.
    fixture.run(&["branch", "other"]);
    git.push(&repo, &main, None).expect("main is pushed");
    let main = of("main");
    assert_eq!(main.commit, Some(head("main")));
    assert!(main.follows);
    assert_eq!(of("other").commit, None);

    // One that was started from what the remote has follows that: it goes
    // under its own name all the same, and follows what it did.
    fixture.run(&["branch", "--track", "fix", "origin/main"]);
    let fix = of("fix");
    assert_eq!((&fix.commit, fix.follows), (&None, true));
    git.push(&repo, &fix, None).expect("fix is pushed");
    assert_eq!(of("fix").commit, Some(head("fix")));
    let followed = fixture.run(&["rev-parse", "--abbrev-ref", "fix@{upstream}"]);
    assert_eq!(followed, "origin/main");

    // One commit of it, and not what it became since: it follows all the
    // same.
    fixture.run(&["checkout", "--quiet", "other"]);
    let looked_at = head("other");
    fixture.commit("later");
    git.push(&repo, &of("other"), Some(&looked_at))
        .expect("the commit is pushed");
    let other = of("other");
    assert_eq!((&other.commit, other.follows), (&Some(looked_at), true));
    let followed = fixture.run(&["rev-parse", "--abbrev-ref", "other@{upstream}"]);
    assert_eq!(followed, "origin/other");
    fixture.run(&["checkout", "--quiet", "main"]);

    // Somebody else pushes.
    let elsewhere = fixture.root.join("elsewhere");
    let there = elsewhere.to_str().expect("a readable path");
    fixture.run(&["clone", "--quiet", "--branch", "main", hub_path, there]);
    fixture.run(&["-C", there, "commit", "--quiet", "--allow-empty", "-m", "b"]);
    fixture.run(&["-C", there, "push", "--quiet"]);
    let theirs = fixture.run(&["-C", there, "rev-parse", "HEAD"]);
    assert_ne!(of("main").commit.as_ref(), Some(&theirs));
    assert!(git.fetch(&repo, false).expect("the remote answers"));
    assert_eq!(of("main").commit.as_ref(), Some(&theirs));
    assert!(!git.fetch(&repo, true).expect("the remote answers"));
    assert!(!repo.join(".git/FETCH_HEAD").exists());

    // What they pushed is not overwritten.
    fixture.commit("mine");
    let refused = git.push(&repo, &of("main"), None);
    let said = refused.expect_err("it is refused").to_string();
    assert!(said.contains("pull them first"), "{said}");
    assert!(!said.contains("fast-forward") && !said.contains("hint"));
    assert_eq!(of("main").commit, Some(theirs));

    std::fs::remove_dir_all(&hub).expect("the remote goes away");
    assert!(matches!(git.fetch(&repo, false), Err(GitError::Refused(_))));
}

/// Makes `branch` from `main`, with one commit that writes `text` in `file`,
/// and returns that commit. `main` is checked out again after.
fn branch_that_writes(fixture: &Fixture, branch: &str, file: &str, text: &str) -> String {
    fixture.run(&["checkout", "--quiet", "-b", branch, "main"]);
    std::fs::write(fixture.repo().join(file), text).expect("write a file");
    fixture.run(&["add", "--force", file]);
    fixture.commit(branch);
    fixture.run(&["checkout", "--quiet", "main"]);
    fixture.run(&["rev-parse", branch])
}

fn merge<'a>(tree: &'a str, onto: &'a str, merged: &'a str) -> MergeCommit<'a> {
    MergeCommit {
        tree,
        onto,
        merged,
        message: "Merge branch 'one'",
        trial: false,
    }
}

#[test]
fn commits_are_put_together_without_touching_a_working_tree() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    fixture.run(&["config", "user.name", "Someone"]);
    fixture.run(&["config", "user.email", "someone@example.invalid"]);
    let main = fixture.run(&["rev-parse", "main"]);
    let one = branch_that_writes(&fixture, "one", "one.txt", "1\n");
    let two = branch_that_writes(&fixture, "two", "two.txt", "2\n");
    let other = branch_that_writes(&fixture, "other", "one.txt", "not 1\n");

    let combined = fixture.git.combine(&repo, &main, &one).expect("combine");
    let Combined::Clean { tree } = combined else {
        panic!("they do not go together: {combined:?}");
    };
    let first = fixture
        .git
        .commit_merge(&repo, merge(&tree, &main, &one))
        .expect("a commit");
    let Combined::Clean { tree } = fixture.git.combine(&repo, &first, &two).expect("combine")
    else {
        panic!("the second does not go with the first");
    };
    let second = fixture
        .git
        .commit_merge(&repo, merge(&tree, &first, &two))
        .expect("a commit");
    assert_eq!(
        fixture
            .git
            .combine(&repo, &second, &other)
            .expect("combine"),
        Combined::Conflict {
            files: vec!["one.txt".to_owned()]
        }
    );

    assert_eq!(fixture.run(&["rev-parse", "main"]), main);
    assert_eq!(fixture.run(&["status", "--porcelain"]), "");
    let shown = fixture.run(&["show", "--no-patch", "--format=%P|%an|%s", &second]);
    assert_eq!(shown, format!("{first} {two}|Someone|Merge branch 'one'"));
    assert_eq!(
        fixture.run(&["ls-tree", "--name-only", &second]),
        "README\none.txt\ntwo.txt"
    );

    // A commit that is not there is not a conflict.
    let nowhere = "0".repeat(main.len());
    assert!(matches!(
        fixture.git.combine(&repo, &main, &nowhere),
        Err(GitError::Refused(_))
    ));
}

#[test]
fn a_trial_is_of_nobody_and_a_merge_is_of_the_user() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let main = fixture.run(&["rev-parse", "main"]);
    let one = branch_that_writes(&fixture, "one", "one.txt", "1\n");
    let tree = fixture.run(&["rev-parse", "one^{tree}"]);
    let trial = MergeCommit {
        trial: true,
        ..merge(&tree, &main, &one)
    };

    // It needs no name, is not signed, and is the same commit each time.
    fixture.run(&["config", "user.useConfigOnly", "true"]);
    fixture.run(&["config", "commit.gpgSign", "true"]);
    fixture.run(&["config", "gpg.program", "false"]);
    let first = fixture.git.commit_merge(&repo, trial).expect("a trial");
    let again = fixture.git.commit_merge(&repo, trial).expect("a trial");
    assert_eq!(first, again);

    let refused = fixture.git.commit_merge(&repo, merge(&tree, &main, &one));
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");

    // That of the user is signed, or not made.
    fixture.run(&["config", "user.name", "Someone"]);
    fixture.run(&["config", "user.email", "someone@example.invalid"]);
    let refused = fixture.git.commit_merge(&repo, merge(&tree, &main, &one));
    assert!(matches!(refused, Err(GitError::Refused(_))), "{refused:?}");
    fixture.run(&["config", "commit.gpgSign", "false"]);
    fixture
        .git
        .commit_merge(&repo, merge(&tree, &main, &one))
        .expect("a commit");
}

#[test]
fn a_worktree_can_be_on_no_branch() {
    let fixture = Fixture::new();
    let one = branch_that_writes(&fixture, "one", "one.txt", "1\n");
    let path = fixture.root.join("apart");
    fixture
        .git
        .add_worktree(&fixture.repo(), &path, Checkout::Detached(&one))
        .expect("add a worktree");
    let listed = fixture.worktrees();
    assert_eq!(listed[1].path, path);
    assert_eq!(listed[1].head, one);
    assert_eq!(listed[1].branch, None);
    assert!(path.join("one.txt").is_file());

    // And be moved to another commit, whatever became of its files.
    let two = branch_that_writes(&fixture, "two", "two.txt", "2\n");
    std::fs::write(path.join("one.txt"), "not 1\n").expect("write a file");
    std::fs::write(path.join("built"), "kept\n").expect("write a file");
    fixture.git.move_to(&path, &two).expect("move it");
    let listed = fixture.worktrees();
    assert_eq!((&listed[1].head, &listed[1].branch), (&two, &None));
    assert!(!path.join("one.txt").exists());
    assert!(path.join("two.txt").is_file() && path.join("built").is_file());
}

#[test]
fn what_would_stop_a_branch_from_moving_forward_is_found_before() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let write = |file: &str, text: &str| {
        let file = repo.join(file);
        std::fs::create_dir_all(file.parent().expect("a directory")).expect("create it");
        std::fs::write(file, text).expect("write a file");
    };
    write(".gitignore", ".env\nout\n");
    write("other", "other\n");
    write("was/a", "a\n");
    fixture.run(&["add", "."]);
    fixture.commit("files");
    let one = {
        fixture.run(&["checkout", "--quiet", "-b", "one"]);
        write("README", "one of the work\n");
        write(".env", "of the work\n");
        write("out/deep", "of the work\n");
        std::fs::remove_dir_all(repo.join("was")).expect("delete it");
        write("was", "a file now\n");
        fixture.run(&["add", "--force", "--all"]);
        fixture.commit("one");
        fixture.run(&["checkout", "--quiet", "main"]);
        fixture.run(&["rev-parse", "one"])
    };
    // What is found is what git refuses for, and nothing else.
    let check = |expected: Option<&[&str]>, committed: bool| {
        let found = fixture.git.in_the_way(&repo, &one);
        match (&found, expected) {
            (Ok(()), None) => {}
            (Err(GitError::InTheWay { files, .. }), Some(expected)) if committed => {
                assert_eq!(files, expected);
            }
            (Err(GitError::NotCommitted { files, .. }), Some(expected)) if !committed => {
                assert_eq!(files, expected);
            }
            _ => panic!("{expected:?} expected, and found {found:?}"),
        }
        if expected.is_some() {
            assert!(fixture.git.fast_forward(&repo, &one).is_err());
        }
    };

    check(None, true);
    write(".env", "mine\n");
    check(Some(&[".env"]), true);
    std::fs::remove_file(repo.join(".env")).expect("delete it");
    write("out", "mine\n");
    check(Some(&["out"]), true);
    std::fs::remove_file(repo.join("out")).expect("delete it");
    write("README", "mine\n");
    check(Some(&["README"]), false);
    write("README", "one\n");
    // Changed and not touched by the merge, or not kept and elsewhere.
    write("other", "mine\n");
    write("new", "mine\n");
    check(None, true);
    fixture.git.fast_forward(&repo, &one).expect("forward");
    assert_eq!(fixture.run(&["rev-parse", "main"]), one);
}

#[test]
fn what_was_worked_on_lately_is_told_by_branch_and_by_day() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let main = fixture.run(&["rev-parse", "main"]);
    let commit_ago = |days: u64, message: &str| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock");
        let date = format!("@{} +0000", now.as_secs() - days * 24 * 60 * 60);
        let made = Command::new("git")
            .arg("-C")
            .arg(fixture.repo())
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(["commit", "--quiet", "--allow-empty", "--message", message])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_COMMITTER_DATE", date)
            .status();
        assert!(made.expect("run git").success());
    };
    fixture.run(&["branch", "merged"]);
    fixture.run(&["switch", "--quiet", "--create", "work"]);
    commit_ago(40, "long ago");
    commit_ago(3, "the last\n\nWith a body.");
    fixture.run(&["switch", "--quiet", "main"]);
    fixture.commit("second");

    let base = fixture.run(&["rev-parse", "main"]);
    let told = fixture.git.branches(&repo, &base, 9).expect("list");
    let brief: Vec<_> = told
        .branches
        .iter()
        .map(|it| (it.name.as_str(), it.subject.as_str(), it.apart))
        .collect();
    assert_eq!(brief.len(), 3);
    // Made in the same second, or nearly: either comes first.
    assert!(brief[..2].contains(&("main", "second", Some((0, 0)))));
    assert!(brief[..2].contains(&("merged", "first", Some((0, 1)))));
    assert_eq!(brief[2], ("work", "the last", Some((2, 1))));
    assert_eq!(told.left_out, 0);
    let work = &told.branches[2];
    assert_eq!(work.commit, fixture.run(&["rev-parse", "work"]));
    let made = fixture.run(&["log", "-1", "--format=%ct", "work"]);
    assert_eq!(work.committed_at.to_string(), made);

    let few = fixture.git.branches(&repo, "", 1).expect("list");
    assert_eq!((few.branches.len(), few.left_out), (1, 2));
    assert_eq!(few.branches[0].apart, None);

    let count = |commit: &str| fixture.git.count_commits(&repo, commit).expect("count");
    assert_eq!((count(&base), count(&main)), (2, 1));

    let days = fixture.git.commits_by_day(&repo, 14).expect("count");
    assert_eq!(days.len(), 14);
    assert_eq!(days.iter().sum::<u32>(), 3, "{days:?}");
    // Midnight can pass meanwhile.
    assert_eq!(days[12] + days[13], 2, "{days:?}");
    assert_eq!(days[9] + days[10], 1, "{days:?}");
}

#[test]
fn a_repository_without_a_commit_has_no_branch() {
    let fixture = Fixture::new();
    let empty = fixture.root.join("empty");
    std::fs::create_dir(&empty).expect("create a directory");
    fixture.run(&["init", "--quiet", &empty.to_string_lossy()]);
    let told = fixture.git.branches(&empty, "", 9).expect("list");
    assert_eq!(told, gypaete_git::Branches::default());
}

#[test]
fn what_a_commit_has_at_some_paths_is_read_and_cloned_without_a_copy() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    std::fs::create_dir_all(repo.join("app/src")).expect("make a folder");
    std::fs::write(repo.join("app/src/main.rs"), "fn main() {}\n").expect("write a file");
    fixture.run(&["add", "app"]);
    fixture.commit("app");
    let head = fixture.run(&["rev-parse", "HEAD"]);
    let entries = fixture
        .git
        .entries(&repo, &head, &["app/", "README", "missing"])
        .expect("read the tree");
    let names: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
    // A folder is its tree; what is not there is left out.
    assert_eq!(names, ["README", "app"]);
    let tree = fixture.run(&["rev-parse", &format!("{head}:app")]);
    assert_eq!(entries[1].1, tree);
    let blob = fixture
        .git
        .blob(&repo, &entries[0].1)
        .expect("read the blob");
    assert_eq!(blob, b"one\n");

    let clone = fixture.root.join("clone");
    let kept = fixture.root.join("clone.git");
    fixture
        .git
        .clone_shared(&repo, &clone, &kept)
        .expect("clone");
    assert!(clone.join(".git").is_file(), "as in a worktree");
    fixture
        .git
        .move_to(&clone, &head)
        .expect("check out the commit");
    let read = std::fs::read_to_string(clone.join("app/src/main.rs")).expect("it is there");
    assert_eq!(read, "fn main() {}\n");
}

/// The same repository twice, as on two computers. The other one has a
/// branch, a tag and a commit that this one lacks.
fn two_clones() -> (Fixture, PathBuf, String) {
    let fixture = Fixture::new();
    let other = fixture.root.join("other");
    let at_other = |args: &[&str]| {
        let path = other.to_string_lossy().into_owned();
        fixture.run(&[&["-C", path.as_str()], args].concat())
    };
    let (from, to) = (fixture.repo(), other.to_string_lossy().into_owned());
    fixture.run(&["clone", "--quiet", &from.to_string_lossy(), &to]);
    at_other(&["checkout", "--quiet", "-b", "secret"]);
    at_other(&["commit", "--quiet", "--allow-empty", "--message", "secret"]);
    at_other(&["checkout", "--quiet", "main"]);
    at_other(&["commit", "--quiet", "--allow-empty", "--message", "second"]);
    at_other(&["tag", "mine"]);
    let head = at_other(&["rev-parse", "HEAD"]);
    (fixture, other, head)
}

#[test]
fn a_branch_is_fetched_from_another_computer_and_nothing_else_changes() {
    let (fixture, other, head) = two_clones();
    let git = &fixture.git;
    let from = Source {
        url: other.to_string_lossy().into_owned(),
        env: Vec::new(),
    };
    let into = "refs/gypaete/desk/main";
    let before = fixture.run(&["rev-parse", "main"]);
    let fetched = git.fetch_from(&fixture.repo(), &from, "main", into);
    assert_eq!(fetched.expect("fetched"), head);
    assert_eq!(
        git.references(&fixture.repo(), "refs/gypaete/desk/")
            .expect("listed"),
        [(into.to_owned(), head.clone())]
    );
    assert_eq!(fixture.run(&["rev-parse", "main"]), before);
    assert_eq!(fixture.run(&["tag", "--list"]), "");
    assert!(!fixture.repo().join(".git/FETCH_HEAD").exists());

    git.set_reference(&fixture.repo(), into, &before)
        .expect("written");
    assert_eq!(fixture.run(&["rev-parse", into]), before);
    let missing = git.fetch_from(&fixture.repo(), &from, "nothing", into);
    assert!(matches!(missing, Err(GitError::Refused(_))), "{missing:?}");
}

#[test]
fn only_the_main_branch_is_served_to_another_computer() {
    let (fixture, other, head) = two_clones();
    // Asked for with options of the repository that would tell more.
    let path = other.to_string_lossy().into_owned();
    for (name, value) in [
        ("uploadpack.hideRefs", "!refs/heads/secret"),
        ("uploadpack.allowAnySHA1InWant", "true"),
    ] {
        fixture.run(&["-C", &path, "config", name, value]);
    }
    let served = serve_branch(&other, "main");
    assert_eq!(served.get_program(), "git");
    // Git starts it through a shell, with a path it is not to follow.
    let words = served
        .get_args()
        .map(|arg| format!("'{}'", arg.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ");
    let served = format!("--upload-pack=unset GIT_PROTOCOL; git {words} #");
    let told = fixture.run(&["ls-remote", &served, &path]);
    assert_eq!(told, format!("{head}\tHEAD\n{head}\trefs/heads/main"));

    let secret = fixture.run(&["-C", &path, "rev-parse", "secret"]);
    let guess = Command::new("git")
        .arg("-C")
        .arg(fixture.repo())
        .args(["fetch", "--quiet", &served, &path, &secret])
        .output()
        .expect("run git");
    assert!(
        !guess.status.success(),
        "a commit that is not told is given"
    );
    fixture.run(&["fetch", "--quiet", &served, &path, "main"]);
    assert_eq!(fixture.run(&["rev-parse", "FETCH_HEAD"]), head);
}

#[test]
fn the_files_of_a_folder_are_read_from_many_commits_at_once() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let first = fixture.run(&["rev-parse", "HEAD"]);
    let folder = repo.join("kept/here");
    std::fs::create_dir_all(folder.join("deep")).expect("make a folder");
    std::fs::write(folder.join("a.md"), "one\n\ntwo").expect("write a file");
    std::fs::write(folder.join("é b.md"), "").expect("write a file");
    std::fs::write(folder.join("deep/c.md"), "deep").expect("write a file");
    std::os::unix::fs::symlink("a.md", folder.join("link.md")).expect("a link");
    fixture.run(&["add", "kept"]);
    fixture.commit("kept");
    let head = fixture.run(&["rev-parse", "HEAD"]);

    let trees = fixture
        .git
        .trees(&repo, &[&first, &head, &head], "kept/here")
        .expect("look for the folder");
    assert_eq!(trees[0], None);
    assert_eq!(trees[1], trees[2]);
    let tree = trees[1].as_deref().expect("it is there");
    let files = fixture.git.files(&repo, tree).expect("read the folder");
    let names: Vec<_> = files.iter().map(|file| (&*file.name, file.size)).collect();
    // Neither the folder in it nor the link.
    assert_eq!(names, [("a.md", 8), ("é b.md", 0)]);
    let objects: Vec<&str> = files.iter().map(|file| file.object.as_str()).collect();
    let blobs = fixture.git.blobs(&repo, &objects).expect("read the files");
    assert_eq!(blobs, [b"one\n\ntwo".to_vec(), Vec::new()]);

    // More than are asked for at once.
    let many = vec![objects[0]; 700];
    let blobs = fixture.git.blobs(&repo, &many).expect("read the files");
    assert_eq!(blobs.len(), 700);
    assert!(fixture.git.blobs(&repo, &["nothing"]).is_err());
}

#[test]
fn what_a_repository_has_around_its_branches_is_told() {
    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    assert_eq!(git.remotes(&repo).expect("git answers"), []);
    assert_eq!(git.main_branch(&repo, "origin").expect("git answers"), None);

    // What is not there can be ignored, and what is kept by mistake.
    let asked = ["target/x", "node_modules/x", "README"];
    let ignored = || -> Vec<(String, bool)> {
        let ignored = git.ignored(&repo, &asked).expect("told").into_iter();
        ignored.map(|it| (it.path, it.by_the_project)).collect()
    };
    assert_eq!(ignored(), []);
    std::fs::write(repo.join(".gitignore"), "/target/\nREADME\n").expect("written");
    // What this user leaves out everywhere is told from it.
    let everywhere = fixture.root.join("everywhere");
    std::fs::write(&everywhere, "node_modules\ntarget\n").expect("written");
    let everywhere = everywhere.to_str().expect("a readable path");
    fixture.run(&["config", "core.excludesFile", everywhere]);
    let expected = [
        ("target/x", true),
        ("node_modules/x", false),
        ("README", true),
    ];
    let expected = expected.map(|(path, by_the_project)| (path.to_owned(), by_the_project));
    assert_eq!(ignored(), expected);

    // The tags that lead there, and no others.
    fixture.run(&["tag", "v0.1.0"]);
    fixture.commit("feat: more");
    let commit = fixture.run(&["rev-parse", "HEAD"]);
    let names = |commit: Option<&str>| -> Vec<String> {
        let tags = git.tags(&repo, commit, 10).expect("listed");
        tags.into_iter().map(|tag| tag.name).collect()
    };
    fixture.run(&["branch", "aside"]);
    fixture.commit("fix: less");
    fixture.run(&["tag", "later"]);
    assert_eq!(names(Some(&commit)), ["v0.1.0"]);
    assert_eq!(names(None).len(), 2);
    let since = |tag, most| git.subjects(&repo, "HEAD", tag, most).expect("read");
    let all = ["fix: less", "feat: more", "first"];
    assert_eq!(since(None, 10), all);
    assert_eq!(since(Some("refs/tags/v0.1.0"), 10), all[..2]);
    assert_eq!(since(None, 1), all[..1]);
    assert!(
        git.names(&repo, "HEAD")
            .is_ok_and(|names| !names.is_empty())
    );

    // A copy that has only what was there before.
    let hub = fixture.root.join("hub.git");
    let hub = hub.to_str().expect("a readable path");
    fixture.run(&["init", "--quiet", "--bare", hub]);
    fixture.run(&["remote", "add", "origin", hub]);
    let remotes = git.remotes(&repo).expect("told");
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(remotes[0].addresses, [hub]);
    assert_eq!(git.unpublished(&repo, "HEAD", "origin").expect("told"), 3);
    fixture.run(&["push", "--quiet", "origin", "aside:main"]);
    assert_eq!(git.unpublished(&repo, "HEAD", "origin").expect("told"), 1);
    fixture.run(&["remote", "set-head", "origin", "main"]);
    let main = git.main_branch(&repo, "origin").expect("told");
    assert_eq!(main.as_deref(), Some("main"));
}

#[test]
fn a_tag_holds_its_message_and_stays_here_until_it_is_sent() {
    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    fixture.run(&["config", "user.name", "Test"]);
    fixture.run(&["config", "user.email", "test@example.org"]);
    let can = |name: &str| git.can_tag(&repo, name).expect("git answers");
    for name in ["", "-d", "a b", "v1..0", "v1.lock"] {
        assert_eq!(can(name), Tagging::NotAName, "{name:?}");
    }
    assert_eq!(can("v0.1.0"), Tagging::Possible);
    let first = fixture.run(&["rev-parse", "HEAD"]);
    fixture.commit("feat: more");
    let message = "The first\n\n# As it is\n- one";
    git.tag(&repo, "v0.1.0", &first, message).expect("made");
    assert_eq!(can("v0.1.0"), Tagging::Exists);
    assert!(git.tag(&repo, "v0.1.0", "HEAD", "again").is_err());
    let told = fixture.run(&["tag", "--list", "--format=%(contents)", "v0.1.0"]);
    assert_eq!(told.trim(), message);
    assert_eq!(fixture.run(&["rev-parse", "v0.1.0^{commit}"]), first);

    let hub = fixture.root.join("hub.git");
    let hub = hub.to_str().expect("a readable path");
    fixture.run(&["init", "--quiet", "--bare", hub]);
    fixture.run(&["remote", "add", "origin", hub]);
    git.push_tag(&repo, "origin", "v0.1.0").expect("sent");
    let there = fixture.run(&["ls-remote", hub]);
    assert!(there.contains("refs/tags/v0.1.0") && !there.contains("refs/heads"));

    // The configuration of the user does not add to what was asked for.
    fixture.run(&["config", "push.followTags", "true"]);
    fixture.commit("feat: again");
    git.tag(&repo, "private", "HEAD", "Mine").expect("made");
    fixture.commit("feat: and again");
    git.tag(&repo, "v0.2.0", "HEAD", "Second").expect("made");
    git.push_tag(&repo, "origin", "v0.2.0").expect("sent");
    let there = fixture.run(&["ls-remote", hub]);
    assert!(there.contains("refs/tags/v0.2.0") && !there.contains("private"));
}

#[test]
fn where_a_push_goes_is_what_git_makes_of_the_configuration() {
    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    let addresses = |name: &str| -> Vec<String> {
        let mut remotes = git.remotes(&repo).expect("told").into_iter();
        let remote = remotes.find(|remote| remote.name == name);
        remote.expect("it is there").addresses
    };
    fixture.run(&["remote", "add", "origin", "short:me/app.git"]);
    fixture.run(&["config", "url.git@host.example:.insteadOf", "short:"]);
    assert_eq!(addresses("origin"), ["git@host.example:me/app.git"]);
    fixture.run(&["config", "url.git@sent.example:.pushInsteadOf", "short:"]);
    assert_eq!(addresses("origin"), ["git@sent.example:me/app.git"]);
    fixture.run(&["config", "--add", "remote.origin.pushurl", "/srv/one"]);
    fixture.run(&["config", "--add", "remote.origin.pushurl", "short:two"]);
    assert_eq!(addresses("origin"), ["/srv/one", "git@host.example:two"]);
    // Several to read from are as many to send to.
    fixture.run(&["config", "--add", "remote.both.url", "/srv/one"]);
    fixture.run(&["config", "--add", "remote.both.url", "/srv/two"]);
    assert_eq!(addresses("both"), ["/srv/one", "/srv/two"]);
}

#[test]
fn an_address_that_is_empty_leads_nowhere() {
    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    let addresses = || git.remotes(&repo).expect("told").remove(0).addresses;
    fixture.run(&["config", "remote.origin.url", ""]);
    assert_eq!(addresses(), [""; 0]);
    // A folder can have the name of the remote.
    fixture.run(&["config", "remote.origin.url", "origin"]);
    assert_eq!(addresses(), ["origin"]);
}

#[test]
fn what_is_not_on_this_computer_is_not_fetched_by_reading() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    fixture.run(&["config", "uploadpack.allowFilter", "true"]);
    std::fs::write(repo.join("a.txt"), "text").expect("written");
    fixture.run(&["add", "a.txt"]);
    fixture.commit("feat: a text");
    let part = fixture.root.join("part");
    let from = format!("file://{}", repo.display());
    let to = part.to_str().expect("a readable path");
    let some = ["clone", "--quiet", "--no-checkout", "--filter=blob:none"];
    fixture.run(&[&some[..], &[&from, to]].concat());
    let object = fixture.run(&["rev-parse", "HEAD:a.txt"]);
    let offline = fixture.git.without_network().expect("there is one");
    assert!(offline.blobs(&part, &[&object]).is_err());
    let read = fixture.git.blobs(&part, &[&object]).expect("fetched");
    assert_eq!(read, [b"text".to_vec()]);
    assert!(offline.blobs(&part, &[&object]).is_ok());
}

#[test]
fn what_runs_before_a_push_is_found() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = Fixture::new();
    let (repo, git) = (fixture.repo(), &fixture.git);
    let hook = || git.push_hook(&repo).expect("told");
    assert_eq!(hook(), None);
    fixture.run(&["config", "core.hooksPath", ".husky"]);
    std::fs::create_dir(repo.join(".husky")).expect("a folder");
    let path = repo.join(".husky/pre-push");
    std::fs::write(&path, "#!/bin/sh\n").expect("written");
    // Git does not run one that is not a program.
    assert_eq!(hook(), None);
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&path, runs).expect("it can run");
    assert_eq!(hook().as_deref(), Some(".husky/pre-push"));
    fixture.run(&["config", "--unset", "core.hooksPath"]);
    assert_eq!(hook(), None);
    fixture.run(&["config", "hook.tests.event", "pre-push"]);
    assert_eq!(hook().as_deref(), Some("hook.tests"));
}

#[test]
fn what_a_remote_lacks_is_read_line_by_line() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let origin = fixture.root.join("origin.git");
    let origin = origin.to_string_lossy();
    fixture.run(&["init", "--quiet", "--bare", &origin]);
    fixture.run(&["remote", "add", "origin", &origin]);
    let head = || fixture.run(&["rev-parse", "HEAD"]);
    let first = head();
    let lacks = |commit: &str| {
        let lacks = fixture.git.not_on(&repo, commit, "origin");
        lacks.expect("compare with the remote")
    };
    // It has nothing: all there is goes there.
    assert_eq!(lacks(&first), std::slice::from_ref(&first));
    fixture.run(&["push", "--quiet", "origin", "main"]);
    assert!(lacks(&first).is_empty());

    // Two branches that conflict, and a merge that adds a word of its own.
    fixture.run(&["checkout", "--quiet", "-b", "fix"]);
    std::fs::write(repo.join("README"), "fixed\n").expect("write a file");
    fixture.run(&["commit", "--quiet", "--all", "--message", "fix it"]);
    fixture.run(&["checkout", "--quiet", "main"]);
    std::fs::write(repo.join("README"), "other\n").expect("write a file");
    std::fs::write(repo.join("é b"), "a\nb").expect("write a file");
    fixture.run(&["add", "."]);
    fixture.run(&["commit", "--quiet", "--message", "other\n\nwith a body"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["merge", "--quiet", "fix"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output();
    assert_eq!(
        merge.expect("run git").status.code(),
        Some(1),
        "it conflicts"
    );
    std::fs::write(repo.join("README"), "resolved\n").expect("write a file");
    fixture.run(&["commit", "--quiet", "--all", "--message", "merge"]);

    let commits = lacks(&head());
    assert_eq!(commits, [head(), format!("^{first}")]);
    let read = |commits: &[String]| {
        let mut read = Vec::new();
        let within = std::time::Duration::from_secs(30);
        fixture
            .git
            .added(&repo, commits, within, &mut |_, added| {
                if let Added::Line { path, number, text } = added {
                    read.push(format!("{path}:{number} {text}"));
                } else if let Added::Message(text) = added
                    && !text.is_empty()
                {
                    read.push(text.to_owned());
                }
            })
            .expect("read what they add");
        read.sort();
        read
    };
    assert_eq!(
        read(&commits),
        [
            "README:1 fixed",
            "README:1 other",
            "README:1 resolved",
            "fix it",
            "merge",
            "other",
            "with a body",
            "é b:1 a",
            "é b:2 b",
        ]
    );
    let within = std::time::Duration::from_secs(30);
    let unknown = ["0123456789".to_owned()];
    let refused = fixture.git.added(&repo, &unknown, within, &mut |_, _| {});
    assert!(refused.is_err());

    // Every file it touches is named, those without a line to read too.
    let before = head();
    std::fs::write(repo.join(".gitattributes"), "*.csv -diff\n").expect("write a file");
    std::fs::write(repo.join("x.csv"), "one\n").expect("write a file");
    std::fs::write(repo.join("utf16"), b"\xff\xfea\0\n\0").expect("write a file");
    std::fs::write(repo.join("logo.png"), b"\0\x01").expect("write a file");
    std::fs::write(repo.join("empty"), "").expect("write a file");
    fixture.run(&["mv", "é b", "moved"]);
    fixture.run(&["rm", "--quiet", "README"]);
    fixture.run(&["add", "."]);
    fixture.run(&["commit", "--quiet", "--message", "names"]);
    let (mut named, mut unread, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    let commits = [head(), format!("^{before}")];
    let read = fixture
        .git
        .added(&repo, &commits, within, &mut |_, added| match added {
            Added::Path(path) => named.push(path.to_owned()),
            Added::Unread(path) => unread.push(path.to_owned()),
            Added::Line { text, .. } => lines.push(text.to_owned()),
            Added::Message(_) => {}
        });
    read.expect("read what it adds");
    named.sort();
    unread.sort();
    lines.sort();
    assert_eq!(
        named,
        [
            ".gitattributes",
            "empty",
            "logo.png",
            "moved",
            "utf16",
            "x.csv"
        ]
    );
    assert_eq!(unread, ["logo.png", "utf16"]);
    // The attributes of a file do not keep it from being read.
    assert_eq!(lines, ["*.csv -diff", "one"]);
}
