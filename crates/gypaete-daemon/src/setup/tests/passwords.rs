//! The two lines on passwords and keys, and what is said of them before
//! commits leave the computer. The project looks with a script of its own, but
//! for one test with the real Betterleaks.

use super::*;

/// Finds each file whose name has "key" in it, in the commits it is given.
const SCAN: &str = "#!/bin/sh\n\
    git log -m --name-only --format= \"$@\" | grep key | sort -u | sed 's/$/:1: a key/' > found\n\
    cat found\n\
    [ ! -s found ]\n";

fn with_a_script(name: &str) -> Project {
    let project = Project::new(name);
    project.write(".gypaete/scan", SCAN);
    project.write(".gitignore", "found\n");
    project.git(&["add", "--all"]);
    project.git(&["update-index", "--chmod=+x", ".gypaete/scan"]);
    project.git(&["commit", "--quiet", "--message", "first"]);
    project.git(&["checkout-index", "--force", "--all"]);
    project
}

#[test]
fn the_history_is_looked_at_on_a_click_and_an_agent_deals_with_what_is_found() {
    let project = with_a_script("history");
    let first = project.line("history");
    assert_eq!(first.state, State::Unknown);
    assert!(first.found.starts_with("Nobody looked"), "{}", first.found);
    assert_eq!(first.agent, None);
    let direct = project.direct("history");
    assert_eq!(direct.label, "Look now");
    assert!(direct.runs[0].starts_with(".gypaete/scan "));
    // To show it, nothing was run.
    assert!(!project.at("app/found").exists());

    let done = project.settle("history").expect("it is done");
    assert!(done.said.contains("found no password"), "{}", done.said);
    assert_eq!(project.state("history"), State::InPlace);

    // What was looked at says nothing of what came after.
    project.write("old.key", "made up");
    project.commit("a key");
    project.git(&["rm", "--quiet", "old.key"]);
    project.commit("out");
    let since = project.line("history");
    assert_eq!(since.state, State::Unknown);
    assert!(since.found.contains("since was not looked at"));

    project.settle("history").expect("it is done");
    let found = project.line("history");
    assert_eq!(found.state, State::ToCorrect);
    assert_eq!(found.places, ["a key · old.key, line 1"]);
    assert_eq!(project.direct("history").label, "Look again");
    let agent = found.agent.expect("an agent can deal with it");
    let request = &agent.request;
    assert!(request.contains("old.key line 1"), "{request}");
    assert!(request.contains("has to be changed there first"));
    assert!(request.contains("Do not rewrite the history unless the user agrees"));
}

#[test]
fn new_ones_do_not_get_in_while_somebody_looks() {
    let project = with_a_script("new-ones");
    let line = project.line("scan");
    assert_eq!(line.state, State::InPlace);
    assert!(
        line.found
            .starts_with(".gypaete/scan looks at what a merge")
    );

    project.all.set_leaks("app", false).expect("it is kept");
    let line = project.line("scan");
    assert_eq!(line.state, State::Missing);
    assert!(line.needs.contains("in the menu of the repository"));
    // The user can still ask for the history to be looked at.
    project.settle("history").expect("it is done");
    assert_eq!(project.state("history"), State::InPlace);
    project.all.set_leaks("app", true).expect("it is kept");
    project.all.set_leaks("", false).expect("it is kept");
    assert!(project.line("scan").found.contains("for all projects"));
    project.all.set_leaks("", true).expect("it is kept");

    // A script that cannot run is allowed to in a worktree.
    let plain = std::os::unix::fs::PermissionsExt::from_mode(0o644);
    std::fs::set_permissions(project.at("app/.gypaete/scan"), plain).expect("it cannot run");
    let line = project.line("scan");
    assert_eq!(line.state, State::ToCorrect);
    assert!(line.direct.is_some());
}

#[test]
fn what_is_sent_says_whether_somebody_looked() {
    let project = with_a_script("sent");
    project.stand_in("gh", "exit 1");
    let leaves = || project.direct("online").leaves;
    assert!(leaves().contains("Nobody looked for passwords"));
    project.settle("history").expect("it is done");
    let said = leaves();
    assert!(said.contains("No password and no key was found"), "{said}");
    project.write("old.key", "made up");
    project.commit("a key");
    assert!(leaves().contains("in the last of them"));
    project.settle("history").expect("it is done");
    assert!(leaves().contains("has 1 password or key"));

    // A version says it only of commits that go with it.
    let there = project.at("there").display().to_string();
    project.git(&["init", "--quiet", "--bare", &there]);
    project.git(&["remote", "add", "origin", &there]);
    let version = || {
        let plan = project.all.plan_version("app", "v1.0.0");
        plan.expect("a plan").leaves
    };
    assert!(version().contains("has 1 password or key"));
    project.git(&["push", "--quiet", "origin", "main"]);
    assert!(!version().contains("password"), "{}", version());
}

#[test]
fn what_the_project_names_is_not_taken_for_a_look() {
    let project = Project::new("named");
    project.write(".github/workflows/ci.yml", "run: gitleaks git\n");
    project.write(".github/workflows/other.yml", "# gitleaks some day\n");
    project.commit("first");
    let line = project.line("scan");
    assert_eq!(line.state, State::Unknown);
    let names = ".github/workflows/ci.yml names gitleaks";
    assert!(line.found.contains(names), "{}", line.found);
    assert!(!line.found.contains("other.yml"));
    let history = project.line("history");
    assert_eq!((history.state, history.direct), (State::Unknown, None));
    assert!(history.needs.contains("install it"));
}

#[test]
fn betterleaks_goes_through_the_history_and_nothing_of_what_it_finds_is_told() {
    let tools = LeakTools {
        words: std::path::PathBuf::new(),
        ..LeakTools::from_env(std::path::Path::new("/"))
    };
    let project = Project::with("betterleaks", tools);
    // Made here, so that this file is not one that has a key.
    let secret = format!("ghp_{}", "a8Fk2LmQ9xZt4RvB7nYc1WsD6eJh3GpU5oKi");
    project.write("pay.js", &format!("// Pays.\ntoken = \"{secret}\"\n"));
    project.commit("first");
    let with_it = project.git(&["rev-parse", "HEAD"]);
    project.write("pay.js", "// Pays.\n");
    project.write("AUTHORS", "someone@harbour-ferries.net\n");
    project.commit("second");

    assert_eq!(project.state("scan"), State::InPlace);
    let done = project.settle("history").expect("it is done");
    let line = project.line("history");
    assert_eq!(line.state, State::ToCorrect, "{line:?}");
    let found = "Betterleaks found 1 password or key; it found 1 other thing as well";
    assert!(line.found.starts_with(found), "{}", line.found);
    let place = format!("pay.js, line 2 · in {}", &with_it[..8]);
    assert!(line.places[0].ends_with(&place), "{:?}", line.places);
    assert!(line.places[1].starts_with("e-mail address · AUTHORS"));
    let request = &line.agent.as_ref().expect("an agent can").request;
    let where_it_is = format!("before: pay.js line 2 of commit {}. ", &with_it[..8]);
    assert!(request.contains(&where_it_is), "{request}");
    let told = format!("{done:?} {:?}", project.all.setup("app"));
    assert!(!told.contains(&secret) && !told.contains("someone@"));
}
