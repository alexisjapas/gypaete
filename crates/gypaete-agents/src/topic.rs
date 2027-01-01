//! What auto-mode tells the agents that work on the topics of a project (ADR
//! 0070), where nobody looks at the work before it is merged.

/// What an agent is asked first, from what one that is started by hand on the
/// same topic is.
pub fn asked_by_auto_mode(first_request: &str) -> String {
    format!(
        "{first_request} Auto-mode started you: once you say that the work is ready, it is \
         reviewed, tested with that of other topics and merged without its user, who is not there \
         to remind you of anything. So tick the steps that are done, move the stage, and have the \
         roadmap and the guide follow before you say it. What is theirs to decide, ask them: it \
         holds back this topic alone."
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
