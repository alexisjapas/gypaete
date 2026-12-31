//! What leaves the computer with a version, and what is said of it before.

use super::*;

const ONLINE: &str = "git@host.example:me/app.git";

fn hub(project: &Project, name: &str) -> String {
    let hub = project.at(name).display().to_string();
    project.git(&["init", "--quiet", "--bare", &hub]);
    hub
}

fn plan(project: &Project, name: &str) -> VersionPlan {
    let planned = project.all.plan_version("app", name);
    planned.expect("planned")
}

fn mark(project: &Project, plan: &VersionPlan) -> Result<String, String> {
    let done = project.all.make_version("app", &made(plan, true));
    done.map(|done| done.said).map_err(|error| error.message)
}

#[test]
fn only_the_version_that_is_named_leaves() {
    let project = Project::new("follow");
    project.commit("first");
    let origin = hub(&project, "hub.git");
    project.git(&["remote", "add", "origin", &origin]);
    project.git(&["push", "--quiet", "origin", "main"]);
    project.git(&["tag", "-a", "v0.1.0-private", "-m", "only here"]);
    project.commit("second");
    project.git(&["config", "push.followTags", "true"]);
    mark(&project, &plan(&project, "v0.2.0")).expect("sent");
    let there = project.git(&["ls-remote", &origin]);
    assert!(there.contains("refs/tags/v0.2.0") && !there.contains("private"));
}

#[test]
fn a_version_is_said_to_go_where_it_goes() {
    let project = Project::new("places");
    project.commit("first");
    let (one, two) = (hub(&project, "one.git"), hub(&project, "two.git"));
    project.git(&["remote", "add", "origin", ONLINE]);
    let leaves = || plan(&project, "v0.2.0").leaves;
    assert!(leaves().contains("goes to host.example/me/app (origin)"));
    // Another address to send to than to read from.
    project.git(&["remote", "set-url", "--push", "origin", &one]);
    assert!(leaves().contains("one.git") && !leaves().contains("host.example"));
    // Two of them, and both are sent to.
    project.git(&["remote", "set-url", "--push", "--add", "origin", &two]);
    let both = plan(&project, "v0.2.0");
    assert!(both.leaves.contains("one.git") && both.leaves.contains("two.git"));
    mark(&project, &both).expect("sent");
    for hub in [&one, &two] {
        assert!(project.git(&["ls-remote", hub]).contains("v0.2.0"));
    }
    // One address that git replaces by another.
    project.git(&["config", "--unset-all", "remote.origin.pushurl"]);
    project.git(&[
        "config",
        "url.git@other.example:.insteadOf",
        "git@host.example:",
    ]);
    assert!(leaves().contains("other.example/me/app"));
}

#[test]
fn a_version_does_not_go_to_another_place_than_was_shown() {
    let project = Project::new("moved");
    project.commit("first");
    let (one, two) = (hub(&project, "one.git"), hub(&project, "two.git"));
    project.git(&["remote", "add", "origin", &one]);
    let shown = plan(&project, "");
    project.git(&["remote", "set-url", "origin", &two]);
    let refused = mark(&project, &shown).expect_err("it is another place");
    assert!(refused.contains("nothing was marked"), "{refused}");
    assert_eq!(project.git(&["tag"]), "");
    assert_eq!(project.git(&["ls-remote", &two]), "");
}

#[test]
fn a_version_that_one_of_two_places_refuses_may_be_at_the_other() {
    let project = Project::new("half");
    project.commit("first");
    let one = hub(&project, "one.git");
    project.git(&["remote", "add", "origin", &one]);
    let nowhere = project.at("nowhere.git").display().to_string();
    project.git(&["remote", "set-url", "--add", "origin", &nowhere]);
    let refused = mark(&project, &plan(&project, "")).expect_err("nobody is there");
    assert!(refused.contains("may have reached some"), "{refused}");
    assert!(project.git(&["ls-remote", &one]).contains("v0.1.0"));
}

#[test]
fn an_address_that_is_empty_is_no_place_to_send_to() {
    let project = Project::new("empty");
    project.commit("first");
    project.git(&["config", "remote.origin.url", ""]);
    assert_eq!(plan(&project, "").leaves, "");
    let line = project.line("online");
    assert_eq!(line.state, State::Missing);
    assert_eq!(line.found, "origin has no address");
    assert!(line.needs.contains("git remote set-url origin"));
    // One that has an address is then the only one.
    project.git(&["remote", "add", "other", ONLINE]);
    assert!(plan(&project, "").leaves.contains("(other)"));
}

#[test]
fn a_hook_that_runs_before_it_goes_is_told() {
    use std::os::unix::fs::PermissionsExt as _;

    let project = Project::new("before");
    project.commit("first");
    let origin = hub(&project, "hub.git");
    project.git(&["remote", "add", "origin", &origin]);
    let before = plan(&project, "");
    assert!(!before.leaves.contains("hook"));
    project.write(".husky/pre-push", "#!/bin/sh\necho no >&2\nexit 1\n");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(project.at("app/.husky/pre-push"), runs).expect("it can run");
    project.git(&["config", "core.hooksPath", ".husky"]);
    // It was not there when the user agreed.
    assert!(mark(&project, &before).is_err());
    let shown = plan(&project, "");
    assert!(
        shown
            .leaves
            .contains("runs on this computer, .husky/pre-push")
    );
    let refused = mark(&project, &shown).expect_err("the hook refuses");
    assert!(refused.contains("could not be sent"), "{refused}");
    assert_eq!(project.git(&["ls-remote", &origin]), "");
}

#[test]
fn what_a_version_starts_and_its_number_are_read_in_what_is_marked() {
    let project = Project::new("commit");
    let workflow = ".github/workflows/release.yml";
    project.write(workflow, "on:\n  push:\n    tags: ['v*']\n");
    project.write("Cargo.toml", "[package]\nversion = \"0.3.0\"\n");
    project.commit("first");
    project.git(&["remote", "add", "origin", ONLINE]);
    let shown = plan(&project, "");
    assert!(shown.starts.contains("release.yml starts"));
    // What the folder has now is not in the version.
    std::fs::remove_file(project.at("app").join(workflow)).expect("removed");
    assert_eq!(plan(&project, "").starts, shown.starts);
    project.write(workflow, "on:\n  workflow_dispatch:\n");
    assert_eq!(plan(&project, "").starts, shown.starts);
    project.write("Cargo.toml", "[package]\nversion = \"0.4.0\"\n");
    assert_eq!(plan(&project, "").names, shown.names);
    project.commit("chore: 0.4.0, by hand");
    let after = plan(&project, "");
    assert_eq!(after.name, "v0.4.0");
    assert!(
        after
            .starts
            .starts_with("Nothing in the files of the project starts")
    );
}

#[test]
fn what_was_not_read_may_start() {
    let project = Project::new("many");
    for at in 0..60 {
        let name = format!(".github/workflows/a{at:02}.yml");
        project.write(&name, "on: workflow_dispatch\n");
    }
    project.commit("first");
    project.git(&["remote", "add", "origin", ONLINE]);
    assert!(plan(&project, "").starts.contains("may start for it"));

    let project = Project::new("others");
    let long = format!("on: workflow_dispatch\n{}", "# a remark\n".repeat(30_000));
    project.write(".github/workflows/long.yml", &long);
    project.write(".woodpecker.yml", "steps: []\n");
    let link = project.at("app/.github/workflows/link.yml");
    std::os::unix::fs::symlink("long.yml", link).expect("a link");
    project.commit("first");
    project.git(&["remote", "add", "origin", ONLINE]);
    let starts = plan(&project, "").starts;
    for name in ["long.yml", "link.yml", ".woodpecker.yml"] {
        assert!(starts.contains(name), "{starts}");
    }
}

#[test]
fn a_signature_is_not_a_line_of_what_a_version_holds() {
    let project = Project::new("signed");
    let gpg = project.at("gpg").display().to_string();
    // It reads all it is given first: git would find nobody at the other end.
    let script = "cat > /dev/null; case \"$*\" in *--verify*) echo '[GNUPG:] GOODSIG 1 Me'; \
                  echo 'gpg: Good signature from Me' >&2; exit 0;; esac\n\
                  echo '[GNUPG:] SIG_CREATED ' >&2\n\
                  printf -- '-----BEGIN PGP SIGNATURE-----\\n\\na\\n-----END PGP SIGNATURE-----\\n'";
    stand_in(&project.folder, "gpg", script);
    project.git(&["config", "gpg.program", &gpg]);
    project.git(&[
        "commit",
        "--quiet",
        "--allow-empty",
        "-S",
        "-m",
        "feat: signed",
    ]);
    project.git(&["config", "log.showSignature", "true"]);
    assert_eq!(plan(&project, "").notes, "v0.1.0\n\n- feat: signed");
}

#[test]
fn a_version_of_another_branch_is_not_forgotten() {
    let project = Project::new("release");
    project.commit("first");
    project.git(&["switch", "--quiet", "--create", "release/1.x"]);
    project.commit("release");
    project.git(&["tag", "-a", "v1.4.0", "-m", "x"]);
    project.git(&["switch", "--quiet", "main"]);
    project.commit("fix: more");
    let line = project.line("versions");
    assert_eq!(line.state, State::InPlace);
    assert!(
        line.found
            .starts_with("v1.4.0 is the last one, on another branch")
    );
    let shown = plan(&project, "");
    assert_eq!(shown.name, "v1.4.1");
    assert_eq!(shown.notes, "v1.4.1\n\n- fix: more");
    assert!(shown.remarks[0].starts_with("v1.4.0 is not on this branch"));
    // One that is behind it is the last one here, and it is said.
    project.git(&["tag", "v1.3.0"]);
    assert_eq!(plan(&project, "").last, "v1.3.0");
    let remarks = plan(&project, "").remarks;
    assert!(
        remarks
            .iter()
            .any(|it| it.starts_with("v1.4.0 is marked as well"))
    );
}
