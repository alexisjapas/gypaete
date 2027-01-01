//! What an agent that is started on a topic is asked first.

/// It is shown before it is sent when the user starts it by hand. On an idea,
/// what is to be decided comes before any work.
#[must_use]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_of_an_idea_asks_before_it_builds() {
        let idea = first_request("one", "One", true);
        assert!(idea.contains("before you build anything"), "{idea}");
        let decided = first_request("one", "One", false);
        assert!(!decided.contains("before you build anything"), "{decided}");
        assert!(decided.contains(".gypaete/topics/one.md"), "{decided}");
    }
}
