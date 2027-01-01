//! What an agent that is started on a topic of the project is asked first.

/// What it is asked, shown before it is sent when it is started by hand. On
/// an idea, what is to be decided comes before any work.
pub fn first_request(name: &str, title: &str, is_idea: bool) -> String {
    let mut text = format!(
        "Work on the topic \u{201c}{title}\u{201d} of this project. Read \
         .gypaete/topics/{name}.md first, and keep it up to date in the same commits as the work."
    );
    if is_idea {
        text.push_str(
            " It is still an idea: before you build anything, work out what there is to decide, \
             and ask it.",
        );
    }
    text
}

/// The same in auto-mode (ADR 0070), where nobody looks at the work before
/// it is merged.
pub fn asked_by_auto_mode(name: &str, title: &str, is_idea: bool) -> String {
    format!(
        "{} Auto-mode started you: once you say that the work is ready, it is reviewed, tested \
         with that of other topics and merged without its user, who is not there to remind you of \
         anything. So tick the steps that are done, move the stage, and have the roadmap and the \
         guide follow before you say it. What is theirs to decide, ask them: it holds back this \
         topic alone.",
        first_request(name, title, is_idea)
    )
}

/// What it is told when the work it said was ready lacks something that its
/// topic is to have.
pub fn told_what_is_missing(why: &str, program: &str) -> String {
    format!(
        "Auto-mode does not merge this work yet: {why}. Correct it, check it with `{program} topic \
         check`, commit it, and say again that the work is ready.",
        program = crate::shell_word(program)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_of_an_idea_asks_before_it_builds() {
        let idea = first_request("one", "One", true);
        assert!(idea.contains("before you build anything"), "{idea}");
        let decided = asked_by_auto_mode("one", "One", false);
        assert!(!decided.contains("before you build anything"), "{decided}");
        assert!(decided.contains(".gypaete/topics/one.md"), "{decided}");
    }
}
