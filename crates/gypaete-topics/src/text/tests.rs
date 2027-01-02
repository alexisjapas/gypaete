use super::*;

const PAGE: &str = "\
# The page of a project

- Kind: feature
- Stage: development
- Meant to last: yes
- Branch: project-page

See at a glance where a project stands.

Without asking each agent.

## Steps

- [x] Choose between drawings
- [ ] The page in the window
  - [ ] its narrow form
- [ ] Try it for a week

## What is left

Which drawing works on a narrow window.
";

fn problems(text: &str) -> Vec<String> {
    let topic = Topic::read(text);
    topic.problems().iter().map(Problem::to_string).collect()
}

/// A file with nothing to correct but what `lines` bring.
fn with(lines: &str) -> String {
    format!("# T\n\n- Stage: idea\n\nWhat for.\n\n{lines}")
}

fn step(done: bool, text: &str) -> Step {
    Step {
        done,
        text: text.to_owned(),
    }
}

#[test]
fn a_file_says_what_a_topic_is() {
    let topic = Topic::read(PAGE);
    assert_eq!(topic.title(), "The page of a project");
    assert_eq!(topic.kind(), Some(Kind::Feature));
    assert_eq!(topic.stage(), Some(Stage::Development));
    assert_eq!(topic.lasting(), Some(true));
    assert_eq!(topic.branches(), ["project-page"]);
    assert_eq!(
        topic.goal(),
        "See at a glance where a project stands.\n\nWithout asking each agent."
    );
    // The one that is indented is a detail of the step above it.
    assert_eq!(
        topic.steps(),
        [
            step(true, "Choose between drawings"),
            step(false, "The page in the window"),
            step(false, "Try it for a week"),
        ]
    );
    assert_eq!(topic.done(), 1);
    assert_eq!(topic.problems(), []);
    assert_eq!(topic.text(), PAGE);
    let numbered: Vec<_> = topic
        .lines()
        .filter_map(|(step, line)| Some((step?, line)))
        .collect();
    assert_eq!(numbered[2], (3, "- [ ] Try it for a week"));
}

#[test]
fn a_new_topic_is_read_as_it_was_asked() {
    let mut draft = Draft {
        title: "  La page\nd'accueil ".to_owned(),
        kind: Some(Kind::Look),
        stage: Stage::Prototype,
        lasting: Some(false),
        theme: Some("Le  bureau".to_owned()),
        needs: vec!["page".to_owned(), "topics".to_owned()],
        branch: Some("home".to_owned()),
        goal: "Voir tous les projets.\n".to_owned(),
        steps: vec!["Dessiner".to_owned(), "Choisir".to_owned()],
    };
    let topic = Topic::new(&draft);
    assert_eq!(
        topic.text(),
        "# La page d'accueil\n\n- Kind: look\n- Stage: prototype\n- Meant to last: no\n\
         - Theme: Le bureau\n- Needs: page, topics\n- Branch: home\n\nVoir tous les projets.\n\n## Steps\n\n- [ ] Dessiner\n\
         - [ ] Choisir\n"
    );
    assert_eq!(topic.problems(), []);

    // The least there can be, which says what is still to be written.
    draft.kind = None;
    draft.lasting = None;
    draft.branch = None;
    draft.theme = None;
    draft.needs.clear();
    draft.goal.clear();
    draft.steps.clear();
    let topic = Topic::new(&draft);
    assert_eq!(topic.text(), "# La page d'accueil\n\n- Stage: prototype\n");
    assert_eq!((topic.kind(), topic.lasting()), (None, None));
    assert_eq!(topic.problems().len(), 1);
    assert!(topic.problems()[0].what.starts_with("it does not say"));
}

#[test]
fn a_change_touches_its_line_and_no_other() {
    let mut topic = Topic::read(PAGE);
    topic.set_stage(Stage::Trial);
    let mut expected = PAGE.replace("Stage: development", "Stage: trial");
    assert_eq!(topic.text(), expected);

    topic.set_step(2, true).expect("a step");
    expected = expected.replace("[ ] The page", "[x] The page");
    assert_eq!(topic.text(), expected);
    topic.set_step(1, false).expect("a step");
    expected = expected.replace("[x] Choose", "[ ] Choose");
    assert_eq!(topic.text(), expected);
    // Said twice, it is said once.
    topic.set_step(1, false).expect("a step");
    topic.add_branch("project-page");
    assert_eq!(topic.text(), expected);

    topic.add_step("Write\n  the guide");
    expected = expected.replace("for a week\n", "for a week\n- [ ] Write the guide\n");
    assert_eq!(topic.text(), expected);
    topic.add_branch("page-2");
    expected = expected.replace("project-page\n", "project-page\n- Branch: page-2\n");
    assert_eq!(topic.text(), expected);
    assert_eq!(topic.branches(), ["project-page", "page-2"]);

    assert_eq!(
        topic.set_step(5, true).map_err(|error| error.to_string()),
        Err("the topic has no step 5: they go from 1 to 4".to_owned())
    );
    assert!(topic.set_step(0, true).is_err());
    assert_eq!(
        Topic::read(with("")).set_step(1, true),
        Err(NoSuchStep::None)
    );
    assert_eq!(topic.text(), expected);
}

#[test]
fn what_gypaete_does_not_know_is_kept() {
    let text = "# T\n\n- Owner: nobody\n- Stage: idea\n- Waits for: the link,\n  then the page\n\
                \nWhat for: a try.\n\n| a | b |\n|---|---|\n\n<!-- a word -->\n";
    let mut topic = Topic::read(text);
    assert_eq!(topic.problems(), []);
    assert_eq!(
        topic.goal(),
        "What for: a try.\n\n| a | b |\n|---|---|\n\n<!-- a word -->"
    );
    topic.set_stage(Stage::Design);
    topic.add_branch("b");
    assert_eq!(
        topic.text(),
        text.replace("idea", "design")
            .replace("then the page\n", "then the page\n- Branch: b\n")
    );
}

#[test]
fn a_file_of_windows_keeps_its_ends_of_lines() {
    let text = PAGE.replace('\n', "\r\n");
    let mut topic = Topic::read(text.as_str());
    assert_eq!(topic.problems(), []);
    assert_eq!(topic.title(), "The page of a project");
    assert_eq!(topic.steps().len(), 3);
    topic.set_stage(Stage::Paused);
    topic.set_step(3, true).expect("a step");
    topic.add_step("More");
    topic.add_branch("other");
    let changed = PAGE
        .replace("Stage: development", "Stage: paused")
        .replace(
            "[ ] Try it for a week\n",
            "[x] Try it for a week\n- [ ] More\n",
        )
        .replace("project-page\n", "project-page\n- Branch: other\n");
    assert_eq!(topic.text(), changed.replace('\n', "\r\n"));
}

#[test]
fn what_is_missing_is_put_where_it_goes() {
    let stage = |text: &str| {
        let mut topic = Topic::read(text);
        topic.set_stage(Stage::Idea);
        assert_eq!(topic.stage(), Some(Stage::Idea), "{text:?}");
        topic.text().to_owned()
    };
    assert_eq!(stage("# T"), "# T\n\n- Stage: idea\n");
    assert_eq!(stage("# T\n"), "# T\n\n- Stage: idea\n");
    assert_eq!(stage("# T\nWhy.\n"), "# T\n\n- Stage: idea\n\nWhy.\n");
    assert_eq!(stage("# T\n\nWhy."), "# T\n\n- Stage: idea\n\nWhy.");
    assert_eq!(stage("# T\n\n\nWhy.\n"), "# T\n\n- Stage: idea\n\nWhy.\n");
    assert_eq!(stage("Why.\n"), "- Stage: idea\n\nWhy.\n");
    assert_eq!(stage(""), "- Stage: idea\n\n");
    assert_eq!(
        stage("# T\n\n- Kind: fix\n\nWhy.\n"),
        "# T\n\n- Kind: fix\n- Stage: idea\n\nWhy.\n"
    );
    // One that is not known is replaced, and a remark under it is kept.
    assert_eq!(
        stage("# T\n\n- Stage: nearly\n  since May\n- Kind: fix\n"),
        "# T\n\n- Stage: idea\n  since May\n- Kind: fix\n"
    );

    let step = |text: &str| {
        let mut topic = Topic::read(text);
        topic.add_step("Do");
        assert_eq!(topic.steps().len(), 1, "{text:?}");
        topic.text().to_owned()
    };
    assert_eq!(step("# T"), "# T\n\n## Steps\n\n- [ ] Do\n");
    assert_eq!(step("# T\n\n"), "# T\n\n## Steps\n\n- [ ] Do\n");
    assert_eq!(step("## Steps"), "## Steps\n\n- [ ] Do\n");
    assert_eq!(step("## Steps\n\n"), "## Steps\n\n- [ ] Do\n");
    assert_eq!(
        step("## steps:\nLater.\n"),
        "## steps:\n\n- [ ] Do\n\nLater.\n"
    );
    assert_eq!(
        step("## Steps\n\n## Left\n"),
        "## Steps\n\n- [ ] Do\n\n## Left\n"
    );
    assert_eq!(
        step("## Steps\n\n\n## Left\n"),
        "## Steps\n\n- [ ] Do\n\n## Left\n"
    );

    // After the details of the last one, with the mark of its list.
    let mut topic = Topic::read("* [x] One\n  - its detail\n\nAfter.\n");
    topic.add_step("Two");
    assert_eq!(
        topic.text(),
        "* [x] One\n  - its detail\n* [ ] Two\n\nAfter.\n"
    );
}

#[test]
fn the_theme_and_the_needs_are_lines_like_the_others() {
    let mut topic = Topic::read(
        "# T\n\n- Stage: idea\n- Theme:  Le projet \n- Needs: link, `other`,\n  page  \n\
         - Needs: link home\n- Branch: b\n\nWhy.\n",
    );
    assert_eq!(topic.problems(), []);
    assert_eq!(topic.theme(), Some("Le projet"));
    assert_eq!(topic.needs(), ["link", "other", "page", "home"]);
    assert_eq!(topic.needs_line(), Some(5));

    // Those that are written on several lines are put on one.
    topic.add_need("link");
    assert!(topic.text().contains("page  \n"));
    topic.add_need("phone");
    topic.set_theme("The\nproject");
    assert_eq!(
        topic.text(),
        "# T\n\n- Stage: idea\n- Theme: The project\n\
         - Needs: link, other, page, home, phone\n- Branch: b\n\nWhy.\n"
    );
    assert!(topic.remove_need("other"));
    assert!(!topic.remove_need("other"));
    for name in ["link", "page", "home", "phone"] {
        assert!(topic.remove_need(name));
    }
    let without = "# T\n\n- Stage: idea\n- Theme: The project\n- Branch: b\n\nWhy.\n";
    assert_eq!(topic.text(), without);
    topic.add_need("link");
    assert_eq!(topic.text(), without.replace("b\n", "b\n- Needs: link\n"));

    assert_eq!(
        problems("# T\n\n- Stage: idea\n- Theme:\n- Theme: A\n- Needs:\n\nWhy.\n"),
        [
            "line 4: Theme is there without a theme",
            "line 5: Theme is there twice, and the first one counts",
        ]
    );
}

#[test]
fn a_file_written_by_hand_is_read_all_the_same() {
    let topic = Topic::read(
        "\u{feff}\n\n# Réglages du C# \u{1f985}  \n* **stage:** `Trial`\n+ KIND : Fix\n\
         Meant to last: No\nBranch: `a`, b c\n- Branch: b\n### Étapes\n+ [X] Écrire\n\
         \n * [ ]\tRelire : vite\n",
    );
    assert_eq!(topic.title(), "Réglages du C# \u{1f985}");
    assert_eq!(topic.stage(), Some(Stage::Trial));
    assert_eq!(topic.kind(), Some(Kind::Fix));
    assert_eq!(topic.lasting(), Some(false));
    assert_eq!(topic.branches(), ["a", "b", "c"]);
    assert_eq!(
        topic.steps(),
        [step(true, "Écrire"), step(false, "Relire : vite")]
    );
    assert_eq!(topic.problems().len(), 1, "{:?}", topic.problems());

    assert_eq!(Topic::read("# Ports for C#\n").title(), "Ports for C#");

    // The way a line was written stays.
    let mut topic = Topic::read("# T #\n\n- **Stage:** idea \nKind : fix\n");
    assert_eq!(topic.title(), "T");
    topic.set_stage(Stage::Design);
    assert_eq!(topic.text(), "# T #\n\n- **Stage:** design\nKind : fix\n");
}

#[test]
fn what_is_wrong_is_said_with_its_line() {
    assert_eq!(
        problems("# T\n\n- Stage: done\n- Kind: big\n- Meant to last: maybe\n\nWhy.\n"),
        [
            "line 3: \"done\" is not a stage: it is one of idea, design, prototype, \
             development, trial, shipped, paused, dropped",
            "line 4: \"big\" is not a kind: it is one of feature, look, fix, study, maintenance",
            "line 5: Meant to last is yes or no, not \"maybe\"",
        ]
    );
    assert_eq!(
        Topic::read("# T\n\n- Stage: done\n").stage_as_written(),
        "done"
    );
    assert_eq!(
        problems("Hello\n\nWhy.\n"),
        [
            "line 1: the file starts with the title of the topic, as `# Title`",
            "it has no stage: a line `- Stage: idea`, or another one, is expected right under \
             its title",
        ]
    );
    // Nothing at all is three things, none of them on a line.
    assert_eq!(Topic::read("").problems().len(), 3);
    assert!(
        Topic::read(" \n\n")
            .problems()
            .iter()
            .all(|p| p.line.is_none())
    );
    assert_eq!(
        problems("# T\n\n- Stage: idea\n- Stage: trial\n\nWhy.\n"),
        ["line 4: Stage is there twice, and the first one counts"]
    );
    assert_eq!(
        problems(&with("- [] a\n- [ ]b\n- [ x ] c\n-[x] d\n")).len(),
        4
    );
    assert_eq!(
        problems(&with("- [ ]\n")),
        ["line 7: this step does not say what it is"]
    );
    assert_eq!(
        problems(&with("<<<<<<< HEAD\n")),
        ["line 7: a conflict of git is left here"]
    );
    assert_eq!(
        problems("# T\n\n- Stage: shipped\n\nWhy.\n\n- [x] a\n- [ ] b\n"),
        ["it is shipped, and one of its steps is not done: do it, or give it a topic of its own"]
    );
}

#[test]
fn what_looks_like_a_step_and_is_none_is_left_alone() {
    let text = with(
        "- [x](https://example.org) is a link\n- [1] a note\n- a word [ ] and a box\n\
         - [x]: address\n\n```md\n- [ ] an example\n~~~\n## Steps\n```\n\n~~~~\n~~~\n\
         - [ ] another\n~~~~\n\n    - [ ] far to the right\n",
    );
    let topic = Topic::read(text.as_str());
    assert_eq!(topic.steps(), []);
    assert_eq!(topic.problems(), []);
    let mut topic = topic;
    topic.add_step("A real one");
    assert_eq!(
        topic.text(),
        format!("{text}\n## Steps\n\n- [ ] A real one\n")
    );
}

#[test]
fn what_is_private_is_said() {
    let said = |line: &str| problems(&with(&format!("{line}\n")));
    let path = |path: &str| {
        vec![format!(
            "line 7: the path {path} is private, and this file is as public as the project"
        )]
    };
    assert_eq!(said("See `/home/ada/notes.md`."), path("/home/ada"));
    assert_eq!(said("In file:///Users/ada."), path("/Users/ada."));
    assert_eq!(said("C:\\Users\\Ada\\x"), path("\\Users\\Ada"));
    assert_eq!(
        said("Ask <ada@example.org>."),
        [
            "line 7: the address ada@example.org is private, and this file is as public as the \
             project"
        ]
    );
    for fine in [
        "~/.local/share, /home/<user>/x and /home/",
        "https://example.org/home/page",
        "git@example.org:ada/app.git, iroh@1.7.0, @types/node, a @ b.org",
    ] {
        assert_eq!(said(fine), Vec::<String>::new(), "{fine}");
    }
}

#[test]
fn a_change_can_be_made_to_any_text() {
    // Whatever the text, what was changed is read back, and the lines that
    // were there still are.
    let pieces = [
        "# T",
        "",
        "- Stage: idea",
        "- Stage:",
        "Stage: é",
        "- [ ] a",
        "- [x]",
        "  b",
        "```",
        "## Steps",
        "- Branch:",
        "\u{feff}",
        "é: ü",
        "- :",
        "[",
        "#",
    ];
    let count = pieces.len();
    for seed in 0..count * count * count {
        for end in ["\n", "\r\n"] {
            let text = [seed % count, seed / count % count, seed / count / count]
                .map(|at| pieces[at])
                .join(end);
            let mut topic = Topic::read(text.as_str());
            assert_eq!(topic.text(), text);
            topic.set_stage(Stage::Paused);
            topic.add_branch("b");
            let steps = topic.steps().len();
            let open = text.contains("```");
            topic.add_step("new");
            assert_eq!(topic.stage(), Some(Stage::Paused), "{text:?}");
            assert_eq!(topic.branches(), ["b"], "{text:?}");
            // In a block of code that nobody closed, nothing is a step.
            if !open {
                assert_eq!(topic.steps().len(), steps + 1, "{text:?}");
                topic.set_step(steps + 1, true).expect("the new step");
                assert!(topic.steps()[steps].done, "{text:?}");
            }
            for line in text.lines().filter(|line| !line.contains("Stage")) {
                assert!(topic.text().contains(line), "{line:?} of {text:?}");
            }
        }
    }
}

#[test]
fn the_rest_is_what_is_neither_the_goal_nor_the_steps() {
    let rest = |text: &str| Topic::read(text).rest();
    let text = "# A\n\n- Stage: idea\n\nWhat for.\n\n## Steps\n\n- [x] One\n  in detail\n- [ ] \
                Two\n\n## Known\n\nThis.\n";
    assert_eq!(rest(text), "## Known\n\nThis.");
    assert_eq!(rest("# A\n\nWhat for.\n"), "");
    // Headings of any language go with the steps they are for, and stay
    // with what else is under them.
    let text =
        "# A\n\nWhat for.\n\n## Etapes\n\n- [ ] Un\n\n## Su\n\nCeci.\n\n## Fin\n\n- [ ] Deux\n";
    assert_eq!(rest(text), "## Su\n\nCeci.");
    let text = "# A\n\n## Known\n\nThis:\n\n- [ ] One\n\nThat.\n";
    assert_eq!(rest(text), "## Known\n\nThis:\n\n\nThat.");
}

#[test]
fn what_is_to_be_decided_is_read_and_changed() {
    let decide = |question: &str| Decision {
        question: question.to_owned(),
        ..Decision::default()
    };
    let before = with("## Steps\n\n- [ ] One\n");
    let mut topic = Topic::read(before.as_str());
    topic.add_decision(&Decision {
        changes: "All\nof it.".to_owned(),
        document: Some("docs/study.md".to_owned()),
        ..decide("Accept the study?")
    });
    topic.add_decision(&decide("Which  bridge\nfirst?"));
    let after = before.replace(
        "- Stage: idea\n",
        "- Stage: idea\n- Decide: [Accept the study?](../../docs/study.md)\n  Changes: All of \
         it.\n- Decide: Which bridge first?\n",
    );
    assert_eq!(topic.text(), after);
    assert_eq!(topic.problems(), []);
    assert_eq!(topic.decisions().len(), 2);
    assert_eq!(topic.decisions()[0].changes, "All of it.");
    assert_eq!(topic.decisions()[1], decide("Which bridge first?"));
    assert_eq!(topic.decision_line(1), Some(6));

    // Asked again, it is what it became.
    topic.add_decision(&decide("Accept the study?"));
    assert_eq!(topic.decisions().len(), 2);
    assert_eq!(topic.decisions()[0], decide("Accept the study?"));

    assert_eq!(topic.remove_decision(0), None);
    assert_eq!(topic.remove_decision(3), None);
    assert_eq!(
        topic.remove_decision(2),
        Some(decide("Which bridge first?"))
    );
    assert!(topic.remove_decision(1).is_some());
    assert_eq!(topic.text(), before);

    // A file without any line has them under its title.
    let mut topic = Topic::read("# T\n\nWhat for.\n");
    topic.add_decision(&Decision {
        refused: "Nothing.".to_owned(),
        ..decide("Go?")
    });
    assert_eq!(
        topic.text(),
        "# T\n\n- Decide: Go?\n  If refused: Nothing.\n\nWhat for.\n"
    );
}

#[test]
fn what_is_wrong_in_a_decision_is_said() {
    let file = |stage: &str, line: &str| format!("# T\n\n- Stage: {stage}\n{line}\n\nWhat for.\n");
    assert_eq!(
        problems(&file("idea", "- Decide: Go?")),
        Vec::<String>::new()
    );
    let empty = problems(&file("idea", "- Decide:"));
    assert_eq!(
        empty,
        ["line 4: Decide is there without what is to be decided"]
    );
    let outside = problems(&file("idea", "- Decide: Read [it](https://example.org)?"));
    assert!(
        outside[0].contains("not a document of the repository"),
        "{outside:?}"
    );
    let shipped = problems(&file("shipped", "- Decide: Go?"));
    assert!(
        shipped[0].starts_with("line 4: it is shipped"),
        "{shipped:?}"
    );
}

#[test]
fn what_there_is_to_try_is_read_and_changed() {
    let text = "# Lamp\n\n- Stage: trial\n\nLight the quay.\n\n## Steps\n\n- [ ] Used\n\n\
                ## To try\n\n### Light it\n\n- Open: The box,\n  with its key\n- **Do**: Turn it\n\
                - Expect: Light\n\n### Put it out\n\nTurn it back.\n\n## Where it stands\n\nThere.\n";
    let mut topic = Topic::read(text);
    let light = Try {
        title: "Light it".to_owned(),
        open: "The box, with its key".to_owned(),
        act: "Turn it".to_owned(),
        expect: "Light".to_owned(),
    };
    assert_eq!(topic.tries().len(), 2);
    assert_eq!(topic.tries()[0], light);
    assert_eq!(topic.tries()[1].act, "Turn it back.");
    // It is told apart from the rest, and what it lacks is said.
    assert_eq!(topic.rest(), "## Where it stands\n\nThere.");
    let wrong: Vec<Option<usize>> = topic.problems().iter().map(|it| it.line).collect();
    assert_eq!(wrong, [Some(20)]);

    // The same title is written again in its place, another one after.
    let out = Try {
        title: "Put it  out".to_owned(),
        act: "Turn it back".to_owned(),
        expect: "No light".to_owned(),
        ..Try::default()
    };
    topic.add_try(&out);
    assert!(topic.problems().is_empty(), "{:?}", topic.problems());
    assert!(topic.text().ends_with(
        "- Expect: Light\n\n### Put it out\n\n- Do: Turn it back\n- Expect: No light\n\n\
         ## Where it stands\n\nThere.\n"
    ));
    assert_eq!(topic.remove_try(3), None);
    assert_eq!(topic.remove_try(1), Some(light));
    assert!(topic.remove_try(1).is_some());
    assert!(
        topic
            .text()
            .ends_with("- [ ] Used\n\n## Where it stands\n\nThere.\n")
    );
}

#[test]
fn the_first_thing_to_try_brings_its_heading() {
    let text = "# Lamp\n\n- Stage: trial\n\nLight the quay.\n";
    let mut topic = Topic::read(text);
    let one = |title: &str| Try {
        title: title.to_owned(),
        act: "Turn it".to_owned(),
        expect: "Light".to_owned(),
        ..Try::default()
    };
    topic.add_try(&one("One"));
    topic.add_try(&one("Two"));
    assert_eq!(
        topic.text(),
        format!(
            "{text}\n## To try\n\n### One\n\n- Do: Turn it\n- Expect: Light\n\n\
             ### Two\n\n- Do: Turn it\n- Expect: Light\n"
        )
    );
    assert_eq!(topic.rest(), "");
    topic.remove_try(2);
    topic.remove_try(1);
    assert_eq!(topic.text(), text);
    // Words that are no such list are text as any other.
    let plain = Topic::read(format!("{text}\n## To try\n\nAll of it.\n"));
    assert!(plain.tries().is_empty());
    assert_eq!(plain.rest(), "## To try\n\nAll of it.");
}
