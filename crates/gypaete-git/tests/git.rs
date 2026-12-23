//! `GitCli` against the real `git`, on repositories made for the test.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use gypaete_git::{Checkout, Git, GitCli, GitError, Worktree};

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
    assert!(matches!(
        fixture.git.fast_forward(&repo, &work),
        Err(GitError::Refused(_))
    ));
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
