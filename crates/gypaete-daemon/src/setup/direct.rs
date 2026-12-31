//! What Gypaete does by itself for a line: what will be written or run is
//! told first, and it is that, or nothing, which is done once the user
//! agreed. What changes files of the project is done in a worktree of its
//! own, which is then ready to be merged as any other.

use std::fs::OpenOptions;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use gypaete_proto::{Card, ErrorReply, InWorktree, SetupDirect, SetupDone, SetupWrite};

use super::audits::{self, Audit};
use super::facts::{AGENTS, CLAUDE, Facts};
use super::look::Found;
use super::own::{self, Whole};
use super::programs::Programs;
use crate::combine::CHECK_SCRIPT;
use crate::pictures::PICTURES_SCRIPT;
use crate::repositories::{Repositories, Reviewing, SETUP_SCRIPT, failed, git_error};

/// What leads Claude Code to the instructions of the others.
const LEADS_THERE: &str = "@AGENTS.md\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) told: SetupDirect,
    does: Does,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Does {
    InWorktree {
        branch: &'static str,
        /// Of the commit.
        message: &'static str,
        /// What the worktree is said to be ready with.
        summary: &'static str,
        steps: Vec<Step>,
    },
    /// Makes a repository of this name at GitHub, and sends this one there.
    PutOnline {
        name: String,
    },
    Ask(Vec<Audit>),
    /// Keeps files on this computer only.
    Keep(Vec<Whole>),
    /// Stops using those that are kept so for a line.
    PutAway(String),
}

impl Plan {
    /// What the branch it is done on is called, but for a number after it.
    pub(super) fn branch(&self) -> Option<&'static str> {
        match self.does {
            Does::InWorktree { branch, .. } => Some(branch),
            Does::PutOnline { .. } | Does::Ask(_) | Does::Keep(_) | Does::PutAway(_) => None,
        }
    }
}

/// What is done to a file of a worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// Lines at its end; it is made if it is not there.
    Add {
        to: &'static str,
        lines: String,
        is_new: bool,
    },
    New {
        name: &'static str,
        text: &'static str,
    },
    Rename {
        from: &'static str,
        to: &'static str,
    },
    MakeProgram(&'static str),
}

impl Step {
    fn told(&self) -> SetupWrite {
        let (what, text) = match self {
            Self::Add { to, lines, is_new } => {
                let what = match is_new {
                    true => format!("{to}, a new file:"),
                    false => format!("Added at the end of {to}:"),
                };
                (what, lines.as_str())
            }
            Self::New { name, text } => (format!("{name}, a new file:"), *text),
            Self::Rename { from, to } => (format!("{from} becomes {to}, as it is."), ""),
            Self::MakeProgram(name) => (format!("{name} is marked as a program."), ""),
        };
        SetupWrite {
            what,
            text: text.trim_end().to_owned(),
        }
    }

    /// The files it changes.
    fn files(&self) -> Vec<&'static str> {
        match self {
            Self::Add { to, .. } => vec![to],
            Self::New { name, .. } | Self::MakeProgram(name) => vec![name],
            Self::Rename { from, to } => vec![from, to],
        }
    }

    /// Does it in a worktree, which is of what is committed: a link there is
    /// not followed, and nothing is written over.
    fn take(&self, at: &Path) -> Result<(), String> {
        let is_plain = |name: &str| {
            let about = at.join(name).symlink_metadata();
            about.is_ok_and(|about| about.is_file())
        };
        let is_committed = |name: &str| match is_plain(name) {
            true => Ok(()),
            false => Err(format!("{name} is not a file that is committed")),
        };
        let done = match self {
            Self::Add { to, lines, .. } => {
                let path = at.join(to);
                let before = match path.symlink_metadata() {
                    Err(_) => String::new(),
                    Ok(_) => {
                        is_committed(to)?;
                        std::fs::read_to_string(&path).map_err(|error| format!("{to}: {error}"))?
                    }
                };
                let gap = if before.is_empty() || before.ends_with('\n') {
                    ""
                } else {
                    "\n"
                };
                let file = OpenOptions::new().append(true).create(true).open(&path);
                file.and_then(|mut file| write!(file, "{gap}{lines}"))
            }
            Self::New { name, text } => {
                let file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(at.join(name));
                file.and_then(|mut file| file.write_all(text.as_bytes()))
            }
            Self::Rename { from, to } => {
                is_committed(from)?;
                if at.join(to).symlink_metadata().is_ok() {
                    return Err(format!("{to} is there already"));
                }
                std::fs::rename(at.join(from), at.join(to))
            }
            Self::MakeProgram(name) => {
                // Its folder could be a link as well.
                is_committed(name)?;
                let real = at.join(name).canonicalize();
                let real = real.map_err(|error| format!("{name}: {error}"))?;
                if !at.canonicalize().is_ok_and(|at| real.starts_with(at)) {
                    return Err(format!("{name} leads out of the project"));
                }
                real.metadata().and_then(|about| {
                    let mut may = about.permissions();
                    may.set_mode(may.mode() | 0o111);
                    std::fs::set_permissions(&real, may)
                })
            }
        };
        done.map_err(|error| format!("{}: {error}", self.files().join(", ")))
    }
}

/// What Gypaete can do for a line of the project called `name`, or nothing.
pub(super) fn plan(key: &str, facts: &Facts, name: &str, programs: &Programs) -> Option<Plan> {
    let plan = match key {
        "online" => put_online(facts, name, programs)?,
        "dependencies" => look_for_faults(facts, programs)?,
        _ => in_worktree(key, facts).or_else(|| on_this_computer(key, facts))?,
    };
    Some(sealed(plan))
}

/// The same, with what tells it from any other.
fn sealed(mut plan: Plan) -> Plan {
    let mut seen = DefaultHasher::new();
    format!("{plan:?}").hash(&mut seen);
    plan.told.seen = format!("{:016x}", seen.finish());
    plan
}

fn in_worktree(key: &str, facts: &Facts) -> Option<Plan> {
    // A worktree starts from a commit, and is merged into a branch.
    if facts.commits.is_none_or(|commits| commits == 0) {
        return None;
    }
    let make_program = |found: &Found<bool>, name| {
        (*found == Found::There(false)).then(|| vec![Step::MakeProgram(name)])
    };
    let (branch, message, summary, steps) = match key {
        "ignored" => {
            let generated = facts.generated.as_ref()?;
            // What is kept already is not left out by a rule.
            if generated.let_in.is_empty() || !generated.kept.is_empty() {
                return None;
            }
            let lines = generated.let_in.iter().map(|name| {
                let folder = if name.starts_with(".env") { "" } else { "/" };
                format!("{name}{folder}\n")
            });
            let add = Step::Add {
                to: ".gitignore",
                lines: lines.collect(),
                is_new: !facts.ignore_file,
            };
            (
                "leave-out",
                "chore: leave out what is generated",
                "What is generated stays out of the history",
                vec![add],
            )
        }
        "shared-instructions" if facts.claude_at == CLAUDE => {
            let leads = Step::New {
                name: CLAUDE,
                text: LEADS_THERE,
            };
            let steps = match (&facts.agents, &facts.claude) {
                (Found::There(_), Found::NotThere) => vec![leads],
                (Found::NotThere, Found::There(_)) => {
                    let rename = Step::Rename {
                        from: CLAUDE,
                        to: AGENTS,
                    };
                    vec![rename, leads]
                }
                _ => return None,
            };
            (
                "same-instructions",
                "docs: give all agents the same instructions",
                "All agents are told the same",
                steps,
            )
        }
        "check" => (
            "check-runs",
            "chore: let the check run",
            "The check can run",
            make_program(&facts.check, CHECK_SCRIPT)?,
        ),
        "prepare" => (
            "setup-runs",
            "chore: let the setup of worktrees run",
            "New worktrees can be prepared",
            make_program(&facts.setup, SETUP_SCRIPT)?,
        ),
        "pictures" => (
            "pictures-run",
            "chore: let the pictures be drawn",
            "The pictures can be drawn",
            make_program(&facts.pictures, PICTURES_SCRIPT)?,
        ),
        _ => return None,
    };
    Some(Plan {
        told: SetupDirect {
            what: "Gypaete can do it, in a worktree of its own: you look at it and merge it as \
                   any other."
                .to_owned(),
            writes: steps.iter().map(Step::told).collect(),
            label: "Do it in a worktree".to_owned(),
            ..SetupDirect::default()
        },
        does: Does::InWorktree {
            branch,
            message,
            summary,
            steps,
        },
    })
}

/// Has what waits in a worktree used without being in the project, or no
/// longer used.
fn on_this_computer(key: &str, facts: &Facts) -> Option<Plan> {
    let own = facts.own.get(key)?;
    let show = |whole: &Whole, is: &str| SetupWrite {
        what: format!("{}, as it is {is}:", whole.name),
        text: whole.text.trim_end().to_owned(),
    };
    if !own.written.is_empty() && own.written != own.kept {
        return Some(Plan {
            told: SetupDirect {
                what: "It is written, and waits in its worktree. Merged, it is in the project, \
                       for everyone. Or it can be kept on this computer only: the project stays \
                       as it is, and what it has one day itself comes first."
                    .to_owned(),
                writes: own.written.iter().map(|it| show(it, "written")).collect(),
                label: "Keep it on this computer only".to_owned(),
                ..SetupDirect::default()
            },
            does: Does::Keep(own.written.clone()),
        });
    }
    if own.kept.is_empty() {
        return None;
    }
    Some(Plan {
        told: SetupDirect {
            what: "It is on this computer only, and is used as the project has none. Gypaete can \
                   stop using it: the project stays as it is."
                .to_owned(),
            writes: own.kept.iter().map(|it| show(it, "kept")).collect(),
            label: "Stop using it".to_owned(),
            ..SetupDirect::default()
        },
        does: Does::PutAway(key.to_owned()),
    })
}

fn put_online(facts: &Facts, name: &str, programs: &Programs) -> Option<Plan> {
    let is_alone = facts.remotes.as_ref().is_some_and(Vec::is_empty);
    let commits = facts.commits.filter(|commits| *commits > 0)?;
    // GitHub takes no other letters in a name.
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_".contains(&byte);
    if !is_alone || facts.branch.is_empty() || !name.bytes().all(is_plain) || !programs.has("gh") {
        return None;
    }
    let commits = match commits {
        1 => "The only commit".to_owned(),
        _ => format!("All {commits} commits"),
    };
    let unseen = if facts.scans.history.is_none() {
        " Nobody looked for passwords and keys in them: this build of Gypaete cannot."
    } else {
        ""
    };
    Some(Plan {
        told: SetupDirect {
            what: format!(
                "Gypaete can do it with gh, the program of GitHub, if it is logged in: it makes \
                 a private repository called {name} in your account there."
            ),
            runs: vec![
                "gh auth status".to_owned(),
                format!("gh repo create {name} --private --source . --remote origin --push"),
            ],
            leaves: format!(
                "{commits} of {} go to GitHub, with every file that was ever in them. There, \
                 only you see it, and whom you let in.{unseen}",
                facts.branch
            ),
            label: "Send it to GitHub".to_owned(),
            ..SetupDirect::default()
        },
        does: Does::PutOnline {
            name: name.to_owned(),
        },
    })
}

/// What is said where there is no copy online and no `gh`.
pub(super) fn to_put_online(facts: &Facts, programs: &Programs) -> Option<String> {
    let is_alone = facts.remotes.as_ref().is_some_and(Vec::is_empty);
    (is_alone && !programs.has("gh")).then(|| {
        "Gypaete can do it at GitHub with its program, gh, which is not on this computer: install \
         it, then log in with \u{201c}gh auth login\u{201d}. For any other place, make an empty \
         repository there, and type in a terminal \u{201c}git remote add origin\u{201d} with its \
         address, then \u{201c}git push -u origin HEAD\u{201d}."
            .to_owned()
    })
}

fn look_for_faults(facts: &Facts, programs: &Programs) -> Option<Plan> {
    let audits = audits::that_can_run(facts, programs);
    if audits.is_empty() {
        return None;
    }
    let mut leaves: Vec<&str> = audits.iter().map(|audit| audit.leaves()).collect();
    leaves.dedup();
    let runs = audits.iter().map(|audit| audit.in_words().to_owned());
    Some(Plan {
        told: SetupDirect {
            what: "Gypaete can look now, with a program that is on this computer. Nothing is \
                   changed."
                .to_owned(),
            runs: runs.collect(),
            leaves: leaves.join(" "),
            label: "Look now".to_owned(),
            ..SetupDirect::default()
        },
        does: Does::Ask(audits),
    })
}

impl Repositories {
    /// Does what the user agreed to for a line.
    pub(super) fn settle_setup(
        &self,
        repository: &str,
        key: &str,
        seen: &str,
    ) -> Result<SetupDone, ErrorReply> {
        let (known, facts) = self.facts_of(repository)?;
        let plan = plan(key, &facts, &known.name, &self.programs);
        let plan = plan.filter(|plan| plan.told.seen == seen).ok_or_else(|| {
            failed("the project is no longer as it was when this was shown: nothing was done")
        })?;
        let elsewhere = |said: String| SetupDone {
            said,
            worktree: String::new(),
        };
        let data_dir = self.data_dir();
        match plan.does {
            Does::Keep(whole) => own::keep(data_dir, &known.name, &whole).map(|()| {
                elsewhere(
                    "It is kept on this computer only. Its worktree is no longer needed."
                        .to_owned(),
                )
            }),
            Does::PutAway(key) => own::put_away(data_dir, &known.name, &key)
                .map(|()| elsewhere("It is no longer used.".to_owned())),
            Does::InWorktree {
                branch,
                message,
                summary,
                steps,
            } => self.settle_in_worktree(&known.name, branch, [message, summary], &steps),
            Does::PutOnline { name } => put_there(&name, &known.path, &self.programs)
                .map(elsewhere)
                .map_err(failed),
            Does::Ask(audits) => self
                .audits
                .ask(&known.path, &audits, &facts, &self.programs)
                .map(elsewhere)
                .map_err(failed),
        }
    }

    fn settle_in_worktree(
        &self,
        repository: &str,
        branch: &str,
        [message, summary]: [&str; 2],
        steps: &[Step],
    ) -> Result<SetupDone, ErrorReply> {
        let wanted = InWorktree {
            repository: repository.to_owned(),
            branch: branch.to_owned(),
            base: String::new(),
        };
        let entered = self.enter_new(&wanted, Path::new("/"))?;
        let at = &entered.place.path;
        let done = (|| {
            for step in steps {
                step.take(at).map_err(failed)?;
            }
            let files: Vec<&Path> = steps.iter().flat_map(Step::files).map(Path::new).collect();
            let mut files = files;
            files.sort_unstable();
            files.dedup();
            self.git.commit(at, &files, message).map_err(git_error)?;
            self.mark_ready(
                &at.to_string_lossy(),
                summary,
                &Card::default(),
                None,
                &Reviewing::default(),
            )
        })();
        if let Err(error) = done {
            // Nobody was in it: nothing is lost with it.
            let root = &entered.place.root;
            let branch = self.git.worktrees(root).ok().and_then(|listed| {
                let made = listed.into_iter().find(|one| one.path == *at)?;
                made.branch
            });
            if let Err(error) = self.git.remove_worktree(root, at, true) {
                log::warn!("the worktree {} stays: {error}", at.display());
            } else if let Some(branch) = branch {
                // It stays when something was committed on it.
                let _ = self.git.delete_branch(root, &branch);
            }
            return Err(error);
        }
        let worktree = entered.place.worktree;
        Ok(SetupDone {
            said: format!("It is ready in the worktree {worktree}: look at it, and merge it."),
            worktree,
        })
    }
}

fn put_there(name: &str, main: &Path, programs: &Programs) -> Result<String, String> {
    let status = programs.run("gh", &["auth", "status"], main)?;
    if !status.succeeded {
        return Err(
            "gh is not logged in to GitHub, and nothing was sent: \u{201c}gh auth login\u{201d}, \
             typed in a terminal, does it"
                .to_owned(),
        );
    }
    let args = [
        "repo",
        "create",
        name,
        "--private",
        "--source",
        ".",
        "--remote",
        "origin",
        "--push",
    ];
    let answer = programs.run("gh", &args, main)?;
    if !answer.succeeded {
        return Err(format!(
            "gh did not go to the end, and the repository can have been made at GitHub without \
             what is in it. It said: {}",
            answer.why()
        ));
    }
    Ok("It is at GitHub, where only you see it.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::look::tests::Folder;
    use super::*;

    #[test]
    fn a_step_writes_nothing_over_and_follows_no_link() {
        let folder = Folder::new("steps");
        folder.write("top/.gitignore", "*.log");
        folder.write("outside", "secret");
        let top = folder.path().join("top");
        let read = |name: &str| std::fs::read_to_string(top.join(name)).expect("read");
        let add = Step::Add {
            to: ".gitignore",
            lines: "target/\n".to_owned(),
            is_new: false,
        };
        add.take(&top).expect("added");
        assert_eq!(read(".gitignore"), "*.log\ntarget/\n");

        let leads = Step::New {
            name: CLAUDE,
            text: LEADS_THERE,
        };
        leads.take(&top).expect("written");
        assert!(leads.take(&top).is_err());
        let rename = Step::Rename {
            from: CLAUDE,
            to: AGENTS,
        };
        rename.take(&top).expect("renamed");
        assert_eq!(read(AGENTS), LEADS_THERE);
        folder.write("top/CLAUDE.md", "Another.\n");
        assert!(rename.take(&top).is_err());

        std::fs::remove_file(top.join(".gitignore")).expect("removed");
        std::os::unix::fs::symlink("../outside", top.join(".gitignore")).expect("a link");
        assert!(add.take(&top).is_err());
        std::os::unix::fs::symlink("..", top.join(".gypaete")).expect("a link");
        folder.write("check", "text");
        assert!(Step::MakeProgram(CHECK_SCRIPT).take(&top).is_err());
        let outside = std::fs::read_to_string(folder.path().join("outside"));
        assert_eq!(outside.expect("read"), "secret");
    }
}
