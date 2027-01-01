use super::*;

/// A topic at a stage that needs others.
fn topic(stage: &str, needs: &[&str]) -> Topic {
    let needs = match needs {
        [] => String::new(),
        needs => format!("- Needs: {}\n", needs.join(", ")),
    };
    Topic::read(format!("# T\n\n- Stage: {stage}\n{needs}\nWhat for.\n"))
}

fn in_main(topics: &[(&str, &str, &[&str])]) -> Vec<Known> {
    let known = topics
        .iter()
        .map(|(name, stage, needs)| Known::in_main(*name, topic(stage, needs)));
    known.collect()
}

fn on_branch(name: &str, main: Option<Topic>, branch: &str, made: Topic) -> Known {
    Known {
        name: name.to_owned(),
        main,
        branches: vec![(branch.to_owned(), made)],
    }
}

fn names<'a>(roadmap: &'a Roadmap, topics: &[usize]) -> Vec<&'a str> {
    let names = topics.iter().map(|at| roadmap.topics[*at].name.as_str());
    names.collect()
}

fn of<'a>(roadmap: &'a Roadmap, name: &str) -> &'a Standing {
    &roadmap.topics[roadmap.find(name).expect("it is there")]
}

/// The examples of the drawing the owner chose.
fn drawing() -> Vec<Known> {
    in_main(&[
        ("topics", "development", &[]),
        ("page", "development", &["topics"]),
        ("graph", "design", &["page"]),
        ("home", "idea", &["graph"]),
        ("together", "shipped", &[]),
        ("second", "trial", &["together"]),
        ("small", "idea", &["second"]),
        ("link", "shipped", &[]),
        ("other", "trial", &["link"]),
        ("afar", "idea", &["other"]),
        ("phone", "idea", &["afar", "home"]),
    ])
}

#[test]
fn what_is_missing_comes_in_the_order_to_do_it_in() {
    let live = HashMap::from([
        ("topics".to_owned(), Live::Working),
        ("graph".to_owned(), Live::Waiting),
    ]);
    let roadmap = Roadmap::new(&drawing(), &live);
    let phone = of(&roadmap, "phone");
    assert_eq!(
        names(&roadmap, &phone.missing),
        ["afar", "topics", "page", "graph", "home"]
    );
    assert_eq!(phone.state, State::Missing(5));
    assert_eq!(of(&roadmap, "afar").state, State::Ready);
    assert_eq!(of(&roadmap, "small").state, State::Ready);
    assert_eq!(of(&roadmap, "second").state, State::Trial);
    assert_eq!(of(&roadmap, "link").state, State::Shipped);
    // What is live comes before what is written.
    assert_eq!(of(&roadmap, "topics").state, State::Working);
    assert_eq!(of(&roadmap, "graph").state, State::Waiting);
    assert_eq!(of(&roadmap, "graph").missing.len(), 2);
    assert_eq!(names(&roadmap, &of(&roadmap, "topics").opens), ["page"]);
    // What is there already waits for nothing.
    assert_eq!(names(&roadmap, &of(&roadmap, "together").opens), [""; 0]);
}

#[test]
fn what_is_put_aside_or_dropped_is_not_there() {
    let roadmap = Roadmap::new(
        &in_main(&[
            ("a", "paused", &[]),
            ("b", "dropped", &[]),
            ("c", "idea", &["a", "b"]),
        ]),
        &HashMap::new(),
    );
    assert_eq!(of(&roadmap, "c").state, State::Missing(2));
    assert_eq!(of(&roadmap, "a").state, State::Paused);
    assert_eq!(of(&roadmap, "b").state, State::Dropped);
}

#[test]
fn wrong_needs_break_nothing() {
    let roadmap = Roadmap::new(
        &in_main(&[
            ("a", "idea", &["b", "a"]),
            ("b", "idea", &["c"]),
            ("c", "idea", &["a", "gone"]),
            ("d", "idea", &["gone"]),
        ]),
        &HashMap::new(),
    );
    assert_eq!(names(&roadmap, &of(&roadmap, "a").missing), ["c", "b"]);
    assert_eq!(names(&roadmap, &of(&roadmap, "b").missing), ["a", "c"]);
    // The file of what is finished may be gone: it is not said to be missing.
    let d = of(&roadmap, "d");
    assert_eq!(
        (d.state, &d.without_a_file[..]),
        (State::Ready, &["gone".to_owned()][..])
    );
}

#[test]
fn a_long_chain_is_followed_to_its_end() {
    let names: Vec<String> = (0..5000).map(|at| format!("t{at:04}")).collect();
    let known: Vec<Known> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let needs: Vec<&str> = names.get(at + 1).map(String::as_str).into_iter().collect();
            Known::in_main(name.as_str(), topic("idea", &needs))
        })
        .collect();
    // Only the first ones: what each one lacks is found by itself.
    let roadmap = Roadmap::new(&known[4000..], &HashMap::new());
    assert_eq!(roadmap.topics[0].missing.len(), 999);
    assert_eq!(roadmap.topics[0].missing[0], 999);
}

#[test]
fn a_branch_says_what_will_be_true_once_it_is_merged() {
    let live = HashMap::new();
    let known = [
        on_branch(
            "page",
            Some(topic("development", &[])),
            "page",
            topic("trial", &[]),
        ),
        // Main does not have this one yet.
        on_branch("new", None, "feat/new", topic("shipped", &["page"])),
        on_branch(
            "again",
            Some(topic("trial", &[])),
            "x",
            topic("shipped", &[]),
        ),
        on_branch(
            "more",
            Some(topic("trial", &[])),
            "y",
            topic("development", &[]),
        ),
        Known::in_main("home", topic("idea", &["page", "again", "more", "new"])),
    ];
    let roadmap = Roadmap::new(&known, &live);
    let page = of(&roadmap, "page");
    assert_eq!(page.from.as_deref(), Some("page"));
    assert_eq!(page.stage, Some(Stage::Development));
    assert_eq!(page.once_merged, Some(Stage::Trial));
    assert_eq!(page.state, State::Ready);
    let new = of(&roadmap, "new");
    assert!(new.only_on_a_branch);
    assert_eq!(
        (new.stage, new.once_merged),
        (Some(Stage::Development), Some(Stage::Shipped))
    );
    // What main has stays there while a branch goes on with it.
    let again = of(&roadmap, "again");
    assert_eq!(
        (again.stage, again.once_merged),
        (Some(Stage::Trial), Some(Stage::Shipped))
    );
    assert_eq!(of(&roadmap, "more").stage, Some(Stage::Trial));
    assert_eq!(
        names(&roadmap, &of(&roadmap, "home").missing),
        ["page", "new"]
    );
}

#[test]
fn the_versions_of_a_topic_are_put_together() {
    let known = gather([
        ("page", "b", "# On b\n"),
        ("home", "", "# Home\n"),
        ("page", "", "# In main\n"),
        ("page", "a", "# On a\n"),
    ]);
    let names: Vec<&str> = known.iter().map(|known| known.name.as_str()).collect();
    assert_eq!(names, ["home", "page"]);
    let page = &known[1];
    assert_eq!(page.main.as_ref().map(Topic::title), Some("In main"));
    let branches: Vec<_> = page
        .branches
        .iter()
        .map(|(b, t)| (&**b, t.title()))
        .collect();
    assert_eq!(branches, [("b", "On b"), ("a", "On a")]);
}

#[test]
fn a_branch_is_tied_by_its_name_or_by_the_file() {
    let written = Topic::read("# T\n\n- Stage: idea\n- Branch: other\n\nWhy.\n");
    let known = on_branch("feat-page", Some(topic("idea", &[])), "mine", written);
    assert!(known.is_worked_on_by("feat/page"));
    assert!(!known.is_worked_on_by("page"));
    // Only what a branch says of itself counts.
    assert!(!known.is_worked_on_by("other"));
    let main = Topic::read("# T\n\n- Stage: idea\n- Branch: other\n\nWhy.\n");
    assert!(Known::in_main("page", main).is_worked_on_by("other"));
}

#[test]
fn what_is_finished_is_shown_only_where_something_open_needs_it() {
    let roadmap = Roadmap::new(
        &in_main(&[
            ("base", "shipped", &[]),
            ("old", "shipped", &["base"]),
            ("never", "dropped", &[]),
            ("tried", "trial", &["old"]),
            ("later", "paused", &[]),
        ]),
        &HashMap::new(),
    );
    assert_eq!(names(&roadmap, &roadmap.open()), ["later", "old", "tried"]);
}

#[test]
fn what_is_wrong_with_needs_is_said_once_for_each() {
    let entry = |name: &str, needs: &[&str]| Entry {
        name: name.to_owned(),
        topic: Ok(topic(if name == "no" { "dropped" } else { "idea" }, needs)),
    };
    let entries = [
        entry("a", &["b"]),
        entry("b", &["c", "d"]),
        entry("c", &["a"]),
        entry("d", &["d", "e", "no"]),
        entry("no", &[]),
    ];
    let said: Vec<String> = problems(&entries)
        .iter()
        .map(|(name, problem)| format!("{name}: {problem}"))
        .collect();
    assert_eq!(
        said,
        [
            "a: line 4: it needs b, which needs c, which needs a: they wait for each other, and \
             none can be first",
            "d: line 4: it needs itself",
            "d: line 4: it needs e, which has no file here. If it is finished and its file was \
             deleted, take it out of this line; if not, correct its name. Until then it is taken \
             as done",
            "d: line 4: it needs no, which is dropped: it will not come",
        ]
    );
}

#[test]
fn a_worktree_is_for_what_is_written_or_else_for_what_it_was_started_on() {
    let named = Topic::read("# T\n\n- Stage: development\n- Branch: local-speech\n");
    let known = [
        Known::in_main("phone", topic("idea", &[])),
        Known::in_main("voice", named),
    ];
    let of = |branch: &str, started_on: &str| {
        topic_of_worktree(&known, branch, started_on).map(|topic| topic.name.as_str())
    };
    assert_eq!(of("voice", ""), Some("voice"));
    assert_eq!(of("local-speech", "phone"), Some("voice"));
    assert_eq!(of("voice-2", "voice"), Some("voice"));
    assert_eq!(of("", "voice"), Some("voice"));
    assert_eq!(of("voice-2", ""), None);
    // The file of the topic is gone.
    assert_eq!(of("other", "other"), None);
}
