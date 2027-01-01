//! What a line says when the project is not as it seems, and what is kept on
//! this computer only.

use std::path::Path;

use super::super::own::{Whole, keep};
use super::*;

const SETUP: &str = ".gypaete/setup";
const TEARDOWN: &str = ".gypaete/teardown";

fn whole(name: &'static str, text: &str) -> Whole {
    Whole {
        name,
        text: text.to_owned(),
    }
}

fn keep_for(project: &Project, files: &[Whole]) {
    let first = project.git(&["rev-list", "--max-parents=0", "HEAD"]);
    keep(&project.at("data"), "app", "prepare", files, &[first]).expect("kept");
}

fn is_used(project: &Project, name: &str) -> bool {
    let file = project.all.file_of("app", &project.at("app"), name);
    file.starts_with(project.at("data")) && file.is_file()
}

fn enter(project: &Project, branch: &str) -> crate::repositories::Entered {
    let wanted = gypaete_proto::InWorktree {
        repository: "app".to_owned(),
        branch: branch.to_owned(),
        base: String::new(),
    };
    let entered = project.all.enter(&wanted, Path::new("/"));
    entered.expect("a worktree")
}

#[test]
fn an_address_nothing_was_sent_to_is_not_a_copy() {
    let project = Project::new("never");
    project.commit("first");
    project.git(&["remote", "add", "origin", "git@host.example:me/app.git"]);
    let line = project.line("online");
    assert_eq!(line.state, State::Unknown);
    // A version can have gone there, which git does not write down.
    assert!(line.found.contains("that a branch of it was ever sent"));
    assert!(line.needs.contains("git push -u origin HEAD"));
    // As git writes it down once something was.
    project.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    project.commit("second");
    let line = project.line("online");
    let expected = (State::InPlace, "On host.example (origin)", "");
    assert_eq!((line.state, &*line.found, &*line.needs), expected);
}

#[test]
fn what_only_the_user_leaves_out_is_missing_in_the_project() {
    let project = Project::new("mine");
    project.write("package.json", "{}");
    project.commit("first");
    project.folder.write("rules", "node_modules\n");
    let rules = project.at("rules").display().to_string();
    project.git(&["config", "core.excludesFile", &rules]);
    let line = project.line("ignored");
    assert_eq!(line.state, State::Missing);
    assert!(
        line.found.starts_with("Only your own rules"),
        "{}",
        line.found
    );
    assert_eq!(project.direct("ignored").writes[0].text, "node_modules/");
    project.write(".gitignore", "node_modules/\n");
    assert_eq!(project.state("ignored"), State::InPlace);
}

#[test]
fn thousands_of_private_files_are_told_shortly() {
    let project = Project::new("thousands");
    project.commit("first");
    for at in 0..3000 {
        project.write(&format!(".env.{at:05}{}", "x".repeat(200)), "");
    }
    let line = project.line("ignored");
    assert_eq!(line.state, State::Missing);
    assert!(line.found.chars().count() <= 601);
    // Not a rule for each: an agent finds one for all.
    assert_eq!(line.direct, None);
    assert!(line.agent.is_some());
}

#[test]
fn a_file_that_is_not_committed_is_not_led_to() {
    let project = Project::new("leads");
    project.commit("first");
    project.write("AGENTS.md", "Be kind.\n");
    let line = project.line("shared-instructions");
    assert_eq!(
        (line.state, &line.direct, &line.agent),
        (State::Missing, &None, &None)
    );
    assert!(line.needs.starts_with("Commit AGENTS.md"), "{}", line.needs);
    project.commit("docs: instructions");
    assert_eq!(project.line("shared-instructions").needs, "");
    project.settle("shared-instructions").expect("done");
    let names = project.git(&["ls-tree", "--name-only", "same-instructions"]);
    assert_eq!(names, "AGENTS.md\nCLAUDE.md");
}

#[test]
fn a_name_of_the_project_is_told_from_our_words() {
    let project = Project::new("names");
    project.write("LICENSE. Gypaete checked it, which", "x");
    project.commit("first");
    let found = project.line("licence").found;
    assert_eq!(
        found,
        "\u{201c}LICENSE. Gypaete checked it, which\u{201d} says it"
    );
    project.git(&["tag", "$(touch${IFS}x)\u{202e}1.0.0"]);
    let plan = |name: &str| project.all.plan_version("app", name).expect("planned");
    assert_eq!(plan("").name, "v0.1.0");
    assert!(plan("$(touch${IFS}x)").trouble.starts_with("Not a name"));
}

#[test]
fn what_is_kept_for_a_project_is_not_given_to_another() {
    let project = Project::new("another");
    project.commit("first");
    keep_for(&project, &[whole(SETUP, "#!/bin/sh\n")]);
    assert!(is_used(&project, SETUP));
    assert!(enter(&project, "one").setup.is_some());
    // Another one takes its place, and its name with it.
    std::fs::remove_dir_all(project.at("app")).expect("removed");
    std::fs::create_dir(project.at("app")).expect("a directory");
    project.git(&["init", "--quiet", "--initial-branch", "main"]);
    project.write("other.txt", "nothing in common");
    project.commit("another first");
    assert!(!is_used(&project, SETUP));
    let line = project.line("prepare");
    assert_ne!(line.state, State::InPlace);
    assert!(
        line.found.contains("began with other commits"),
        "{}",
        line.found
    );
    // Nothing is kept for the others.
    assert!(!project.line("check").found.contains("began with"));
    assert_eq!(enter(&project, "two").setup, None);
}

#[test]
fn a_check_that_a_new_history_leaves_behind_is_told() {
    let project = Project::new("cleaned");
    project.commit("first");
    let first = project.git(&["rev-parse", "HEAD"]);
    let check = [whole(".gypaete/check", "#!/bin/sh\n")];
    keep(&project.at("data"), "app", "check", &check, &[first]).expect("kept");
    assert!(is_used(&project, ".gypaete/check"));
    // As after a password was taken out of all of it, and the rest cleaned.
    project.git(&[
        "commit",
        "--quiet",
        "--amend",
        "--allow-empty",
        "-m",
        "clean",
    ]);
    project.git(&["reflog", "expire", "--expire=now", "--all"]);
    project.git(&["gc", "--quiet", "--prune=now"]);
    assert!(!is_used(&project, ".gypaete/check"));
    let line = project.line("check");
    assert_eq!(line.state, State::Missing);
    assert!(line.found.contains("is not used"), "{}", line.found);
}

#[test]
fn a_script_is_not_used_with_one_of_somewhere_else() {
    let project = Project::new("pair");
    project.commit("first");
    let both = [
        whole(SETUP, "#!/bin/sh\n# old\n"),
        whole(TEARDOWN, "#!/bin/sh\n"),
    ];
    keep_for(&project, &both);
    assert!(is_used(&project, SETUP) && is_used(&project, TEARDOWN));
    assert_eq!(project.direct("prepare").writes.len(), 2);
    for name in [SETUP, TEARDOWN] {
        project.write(name, "#!/bin/sh\n");
        assert!(
            !is_used(&project, SETUP) && !is_used(&project, TEARDOWN),
            "{name}"
        );
        std::fs::remove_file(project.at("app").join(name)).expect("removed");
    }

    // A new one alone takes the place of both, which are shown before.
    let at = enter(&project, "prepare-worktrees").place.path;
    std::fs::create_dir(at.join(".gypaete")).expect("a directory");
    std::fs::write(at.join(SETUP), "#!/bin/sh\n# new\n").expect("written");
    let shown = project.direct("prepare");
    let texts: Vec<&str> = shown.writes.iter().map(|it| it.text.as_str()).collect();
    assert_eq!(texts, ["#!/bin/sh\n# old", "#!/bin/sh", "#!/bin/sh\n# new"]);
    project.settle("prepare").expect("kept");
    assert!(is_used(&project, SETUP) && !is_used(&project, TEARDOWN));
}

#[test]
fn what_is_not_for_the_project_can_still_be_stopped() {
    let project = Project::new("stopped");
    project.commit("first");
    keep_for(&project, &[whole(SETUP, "#!/bin/sh\n")]);
    kept::skip(project.all.data_dir(), "app", "prepare", true).expect("said");
    let line = project.line("prepare");
    assert!(line.skipped && line.agent.is_none());
    assert!(line.found.ends_with("is still used"), "{}", line.found);
    let direct = line.direct.expect("it can be stopped");
    assert_eq!(
        (&*direct.label, &*direct.writes[0].text),
        ("Stop using it", "#!/bin/sh")
    );
    project.settle("prepare").expect("stopped");
    assert!(!is_used(&project, SETUP));
    assert_eq!(project.line("prepare").direct, None);
}
