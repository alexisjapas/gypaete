//! What an agent is asked for the lines that need one: what has to be
//! understood of the project, or decided with its user. The user reads it
//! before, and can change it.
//!
//! What a file of the repository says is not repeated here: it can come from
//! anyone, and the agent reads it as what it is.

use gypaete_agents::Agent;
use gypaete_proto::{SetupAgent, SetupState as State};

use super::facts::Facts;
use super::look::Found;
use crate::areas::AREAS_FILE;
use crate::combine::CHECK_SCRIPT;
use crate::pictures::{DRAWN_FROM, PICTURES_SCRIPT};
use crate::repositories::{REVIEW_RULES, SETUP_SCRIPT, TEARDOWN_SCRIPT};

/// The branches of the lines whose files can be kept on this computer only.
pub(super) const BRANCHES: [(&str, &str); 4] = [
    ("prepare", "prepare-worktrees"),
    ("check", "check-script"),
    ("review", "review-rules"),
    ("areas", "names-of-parts"),
];

/// What each of them ends with.
const ALWAYS: &str = "Look at what is there before you write anything, keep it short, and commit \
                      it on this branch. Decide the details yourself: ask the user only what \
                      matters and that you cannot find out.";

/// The agent that settles a line in this state, or nothing where none can,
/// or has to.
pub(super) fn agent(key: &str, state: State, facts: &Facts) -> Option<SetupAgent> {
    let is_wanted = match state {
        State::Missing | State::ToCorrect => true,
        // Whether it is worth it is for the user to say.
        State::Unknown => matches!(
            key,
            "licence" | "ignored" | "dependencies" | "shared-instructions" | "prepare"
        ),
        State::InPlace | State::NothingToDo | State::NotAvailable => false,
    };
    if !is_wanted {
        return None;
    }
    let (branch, request) = asked(key, state, facts)?;
    Some(SetupAgent {
        branch: branch.to_owned(),
        request: format!("{request} {ALWAYS}"),
    })
}

fn asked(key: &str, state: State, facts: &Facts) -> Option<(&'static str, String)> {
    let is_there = |found: &Found<String>| found.is_there();
    Some(match key {
        // What cannot be read is not written over.
        "licence" if facts.licence == Found::NotThere => (
            "licence",
            "This project has no licence. Ask the user whether others are to see it and what \
             they may do with it, and explain in plain words what the few usual choices mean, \
             MIT, Apache 2.0 and GPL among them, and what it means to have none. Check that what \
             the project depends on allows the one they choose. Then write it with its exact \
             text, and name it where the manifest of the project has a place for it."
                .to_owned(),
        ),
        "readme" => (
            "readme",
            "Write a README.md for this project, for someone who has never heard of it: what it \
             is in one sentence, what it is good for, how to begin, and where to read more. Say \
             only what is true today, and try the commands you write."
                .to_owned(),
        ),
        "ignored" if state == State::ToCorrect => (
            "leave-out",
            "Files that are generated, or private to one computer, are kept in the history of \
             this project: look at `git ls-files` for folders of builds and of dependencies, and \
             for files such as `.env`. Take them out of what git keeps without deleting them \
             from the disk, and have `.gitignore` leave them out. If one holds passwords or \
             keys, tell the user which files and where they are used, without repeating what \
             they hold: they have to be changed there, since the history still has them. Do not \
             rewrite the history."
                .to_owned(),
        ),
        "ignored" => (
            "leave-out",
            "Have `.gitignore` leave out what this project generates and what is private to one \
             computer: builds, dependencies that are installed, caches, files such as `.env`. \
             Find out what its programs write, and add no rule for what it does not have."
                .to_owned(),
        ),
        "dependencies" if !facts.uses.is_empty() => (
            "dependencies",
            "Find out whether what this project depends on has known faults, with the usual \
             program for its language, which the user may have to install: ask before you \
             install anything. Tell the user in plain words what was found and whether it \
             matters for this project, and update what has a corrected version, with the tests \
             run after. Leave alone what would need a large change, and say so."
                .to_owned(),
        ),
        "instructions" => (
            "instructions",
            "Write AGENTS.md for this repository, and CLAUDE.md with the only line `@AGENTS.md`, \
             which leads Claude Code to it. It is for agents that work here and know nothing of \
             it: what the project is in a line, where things are, how to build it and to try it, \
             and the rules that cannot be guessed from the code. Every agent reads it each time \
             it starts, so leave out what they would find by themselves, and try the commands \
             you write."
                .to_owned(),
        ),
        "shared-instructions" if is_there(&facts.agents) && is_there(&facts.claude) => (
            "same-instructions",
            format!(
                "This repository has instructions for agents in two files, AGENTS.md and {}, and \
                 Claude Code reads only the second one. Bring them together in AGENTS.md without \
                 losing a rule, and have the other one only hold the line `@AGENTS.md`, which \
                 leads there, and what is for Claude Code alone. Where they contradict each \
                 other and nothing in the repository settles it, ask the user which one is \
                 right.",
                facts.claude_at
            ),
        ),
        "shared-instructions" => (
            "same-instructions",
            format!(
                "The instructions of this repository for agents are in {} only, and not every \
                 agent reads that file: Claude Code looks for CLAUDE.md, and most others for \
                 AGENTS.md. Have the text in AGENTS.md at the top, with what it leads to still \
                 right, and the only line `@AGENTS.md` in a CLAUDE.md beside it.",
                if is_there(&facts.agents) {
                    "AGENTS.md"
                } else {
                    facts.claude_at
                }
            ),
        ),
        "topics" => (
            "topics",
            format!(
                "Write down what this project works on, one topic for each thing that is worked \
                 on or planned, with `gypaete topic new`: `gypaete topic --help` says how. {} Ask \
                 the user what the project is after and what matters the most only if nothing \
                 there says it, and give them the list at the end. Say what each topic \
                 needs of the others, as it is what the page of the project draws. Write nothing \
                 private: no name of a person or of a computer.",
                match &facts.plan {
                    // One of a few fixed names, whatever its capitals.
                    Some(plan) => format!("Begin with {plan}, which says where it is going."),
                    None => "Begin with what its files and its last commits say.".to_owned(),
                }
            ),
        ),
        "topics-mistakes" => (
            "topics-mistakes",
            "Correct the topics of this repository: `gypaete topic check` says what is wrong in \
             which file of `.gypaete/topics`, and `gypaete topic --help` how they are written. \
             Change only these files, and nothing of what the topics mean."
                .to_owned(),
        ),
        "prepare" => (
            "prepare-worktrees",
            format!(
                "Write `{SETUP_SCRIPT}` for this repository, if it needs it: an executable script \
                 that Gypaete runs without arguments from the top of each new worktree, before \
                 its agent starts. A worktree has only what is committed. The script brings what \
                 is missing: private files such as `.env`, copied from the main working tree, \
                 which is in `$GYPAETE_REPOSITORY`, and what has to be installed. It has to be \
                 quick, and to end with 0 when all is well. Never print what a private file \
                 holds, nor commit it. If the project keeps something for each worktree outside \
                 of it, write `{TEARDOWN_SCRIPT}` as well: it runs in the main working tree once \
                 a worktree was removed, which is told in `$GYPAETE_WORKTREE`."
            ),
        ),
        "check" => (
            "check-script",
            Agent::asked_to_write_the_check(CHECK_SCRIPT),
        ),
        "review" => (
            "review-rules",
            format!(
                "Write `{REVIEW_RULES}` for this repository: a short text for the agent that \
                 reads the work of another before the user does. It says what to look at the \
                 most here: what must never break, the mistakes that came back, the rules that \
                 nothing checks. Find them in the instructions and in the history of the \
                 corrections, and leave out what holds for any project. Say at the end that the \
                 user can add what worries them."
            ),
        ),
        "areas" => (
            "names-of-parts",
            format!(
                "Write `{AREAS_FILE}` for this repository: one line for each part of it, the \
                 start of its path and then its name in the words of the user, such as \
                 `src/payments/ the payments`. A review says with them what a change touches, to \
                 someone who does not read code. The longest start wins, and a line that starts \
                 with `#` is a remark. Take the names from what the project shows and from its \
                 documentation, and say at the end which ones you were not sure of."
            ),
        ),
        "history" => (
            "passwords-in-the-history",
            format!(
                "Passwords or keys seem to be in what this project committed before: {}. `git \
                 show` with the commit shows each. Never repeat one: not in what you say, nor in \
                 a file, a commit or a command. Some can be examples or tests: say which ones, \
                 and why. For each that is real, tell the user what it opens and where it is \
                 used, and that it has to be changed there first: if the project was ever sent \
                 somewhere, others can have it, and to take it out of the history does not make \
                 it secret again. Then have the project read the new one from a file that \
                 `.gitignore` leaves out. Do not rewrite the history unless the user agrees once \
                 you told them what it does: every commit since gets another name, every copy \
                 and worktree has to be made again, what is online has to be replaced by force, \
                 and copies that others have still hold it.",
                facts.scans.for_an_agent()
            ),
        ),
        "pictures" => (
            "pictures-script",
            format!(
                "Write `{PICTURES_SCRIPT}` for this repository, if it has something to look at: \
                 an executable script that is given a directory, and writes in it one PNG for \
                 each scene, named by the scene. Gypaete runs it before and after a change, and \
                 shows the scenes that differ: they must not depend on the time, on chance or on \
                 what is private, and use made-up contents. Write `{DRAWN_FROM}` as well: the \
                 files and folders the scenes are drawn from, a path a line, without which \
                 nothing is drawn. Begin with a few scenes, and run it twice to see that the \
                 pictures are the same. If the project has nothing to look at, say so and write \
                 nothing."
            ),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_for_a_line_is_looked_for_on_the_branch_it_is_asked_on() {
        for (key, branch) in BRANCHES {
            let facts = super::super::lines::tests::bare();
            let asked = asked(key, State::Missing, &facts).expect("an agent can");
            assert_eq!(asked.0, branch);
        }
    }
}
