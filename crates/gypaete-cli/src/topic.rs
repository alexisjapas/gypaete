//! `gypaete topic`: the topics of a project (ADR 0066), read and changed in
//! the files of the working tree the command is typed in. No daemon is asked
//! nor started.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use gypaete_daemon::{Git as _, GitCli};
use gypaete_topics::{
    DIRECTORY, Decision, Draft, Entry, Kind, Known, LINES_TOLD, Problem, Roadmap, Stage, State,
    Topic, Topics, TopicsError, Try, name_of, on, roadmap,
};

use crate::args::{Argument, Arguments, flag};
use crate::{columns, explain, print, say};

/// What `gypaete topic --help` prints. People and agents read it.
pub(crate) const HELP: &str = "\
Usage: gypaete topic <command>

The topics of a project are what it works on for a while: a feature, a look, a
study. Each one is a small text file in .gypaete/topics, that is committed with
the work it is about and can be written by hand as well. These commands read
and change the files of the folder they are typed in.

Commands:
  list [--all]              List the topics; --all with the finished ones
  show [<topic>]            Show one, its steps numbered, what is missing
                            before it and what it opens the way to; without a
                            name, the one the branch works on
  new [options] <title>     Write the file of a new topic, and print where it
                            is
      -n, --name <name>         What it is called, instead of a name made from
                                the title
      -g, --goal <text>         What it is for, in a few sentences
      -k, --kind <kind>         feature, look, fix, study or maintenance
      -s, --stage <stage>       Where it stands, instead of idea
      --lasting | --throw-away  Meant to last, or a try to throw away
      -t, --theme <theme>       The part of the project it is about, in a word
                                or two; topics of one theme are shown together
      --needs <topic>           A topic that has to be done before it; once for
                                each
      -b, --branch <branch>     The branch that works on it, when its name is
                                not that of the topic
      --step <text>             A step; once for each
  stage <topic> <stage>     Say where it stands
  step <topic> <number>...  Say that steps are done
      --undo                    That they are not
      --add <text>              Add a step instead
  theme <topic> <theme>     Say which part of the project it is about
  needs <topic> <other>...  Say which topics have to be done before it
      --undo                    That they do not
  branch <topic> [<branch>] Say that a branch works on it, this one by default.
                            A branch that has the name of the topic is tied to
                            it already
  decide <topic> <question> Say that its owner has something to decide, which
                            they see with all that waits for them. The same
                            question again writes it anew
      --read <file>             The document of the repository to read first
      --changes <text>          What it changes for them
      --recommended <text>      What you recommend
      --refused <text>          What happens if they refuse
      --undo [<number>]         It is decided: take it out. `show` has the
                                numbers
  try <topic> <title>       Say that its owner has something to try, which they
                            see on the page of the project once the topic is in
                            trial. The same title again writes it anew
      --open <text>             What to open, or to have, before
      --do <text>               What to do
      --expect <text>           What happens when it works
      --undo <number>           It works: take it out. `show` has the numbers
  check [<topic>...]        Say what is to be corrected in the files, and fail
                            if anything is: a need that names no topic, or
                            topics that wait for each other, too

Stages, in their order; some can be skipped:
  idea         Wanted; nothing is decided
  design       Being thought through: drawings, a decision record
  prototype    Something rough is being made, to learn from
  development  Being built for good
  trial        In the project, and being tried in real use
  shipped      Finished
  paused       Put aside, to be taken up again; the text says why
  dropped      It will not be done; the text says why

What a topic needs is there once it is in trial or shipped. A need that has no
file is taken as done: the files of what is finished are deleted when a
milestone is closed, and `check` then says which lines still name them.

For an agent: change the topic of your work with the work, in the same commit,
when a step is done, when the plan changes and before you say that you are
ready. The stage is the one that will be true once your branch is merged. A
file is as public as the project: no name of a computer, a session or an
account, no path of a home directory, no private note. Do not write who works
on it now, nor that it is reviewed, ready or merged: Gypaete knows it.

When you move a topic to trial, write with `try` what its owner has to try, a
few things at most: what only real use can tell, and not what tests cover. They
did not follow the work: say where to click or what to type, and what they
should see. They answer on the page, and what they found comes back to an agent.

A decision that is the owner's goes in its topic with `decide`, unless a
`gypaete ask` is open for it: they are to find it once. `gypaete ask --help`
says which are theirs: the details are yours, and need no line. Take it out in
the commit that writes the answer down. A decision record that is still
proposed is found by itself, and needs no line.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TopicCommand {
    Help,
    List {
        /// With those that are finished.
        all: bool,
    },
    /// `None` for the one the branch works on.
    Show(Option<String>),
    New {
        /// `None` for one made from the title.
        name: Option<String>,
        draft: Draft,
    },
    Stage {
        topic: String,
        stage: Stage,
    },
    Step {
        topic: String,
        steps: Vec<usize>,
        done: bool,
    },
    AddStep {
        topic: String,
        text: String,
    },
    Theme {
        topic: String,
        theme: String,
    },
    Needs {
        topic: String,
        others: Vec<String>,
        /// `false` when it does not need them.
        needed: bool,
    },
    Branch {
        topic: String,
        /// `None` for the one that is checked out.
        branch: Option<String>,
    },
    Decide {
        topic: String,
        decision: Decision,
        /// The document, as it was typed.
        document: Option<PathBuf>,
    },
    Decided {
        topic: String,
        /// From 1; `None` for the only one there is.
        number: Option<usize>,
    },
    Try {
        topic: String,
        new: Try,
    },
    Tried {
        topic: String,
        /// From 1.
        number: usize,
    },
    /// Every topic when none is named.
    Check(Vec<String>),
}

/// Parses what follows `topic`. The error is a sentence for the user.
pub(crate) fn parse(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut args = args.into_iter();
    let action = args.next();
    let rest: Vec<String> = args.collect();
    if rest
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        return Ok(TopicCommand::Help);
    }
    match action.as_deref() {
        None | Some("-h" | "--help" | "help") => Ok(TopicCommand::Help),
        Some("list" | "ls") => match rest.as_slice() {
            [] => Ok(TopicCommand::List { all: false }),
            [option] if matches!(option.as_str(), "-a" | "--all") => {
                Ok(TopicCommand::List { all: true })
            }
            _ => Err("topic list expects --all or nothing".to_owned()),
        },
        Some("show") => match words("topic show", rest)?.as_slice() {
            [] => Ok(TopicCommand::Show(None)),
            [topic] => Ok(TopicCommand::Show(Some(topic.clone()))),
            _ => Err("topic show expects one topic at most".to_owned()),
        },
        Some("new") => parse_new(rest),
        Some("stage") => match words("topic stage", rest)?.as_slice() {
            [topic, stage] => Ok(TopicCommand::Stage {
                topic: topic.clone(),
                stage: stage.parse().map_err(explain)?,
            }),
            _ => Err("topic stage expects a topic, then a stage".to_owned()),
        },
        Some("step") => parse_step(rest),
        Some("theme") => {
            let mut words = words("topic theme", rest)?.into_iter();
            let topic = words.next();
            // A theme that was not quoted is one all the same.
            let theme = words.collect::<Vec<_>>().join(" ");
            match topic {
                Some(topic) => Ok(TopicCommand::Theme {
                    topic,
                    theme: a_theme(theme)?,
                }),
                None => Err("topic theme expects a topic, then its theme".to_owned()),
            }
        }
        Some("needs") => parse_needs(rest),
        Some("branch") => match words("topic branch", rest)?.as_slice() {
            [topic] => Ok(TopicCommand::Branch {
                topic: topic.clone(),
                branch: None,
            }),
            [topic, branch] => Ok(TopicCommand::Branch {
                topic: topic.clone(),
                branch: Some(a_branch(branch.clone())?),
            }),
            _ => Err("topic branch expects a topic, then a branch or nothing".to_owned()),
        },
        Some("decide") => parse_decide(rest),
        Some("try") => parse_try(rest),
        Some("check") => words("topic check", rest).map(TopicCommand::Check),
        Some(other) => Err(format!(
            "topic has no command {other:?}: it has list, show, new, stage, step, theme, needs, \
             branch, decide, try and check"
        )),
    }
}

/// The arguments of a command that has no option.
fn words(command: &'static str, args: Vec<String>) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut args = Arguments::new(command, args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, _) => return Err(args.unknown(&option)),
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    Ok(words)
}

fn parse_new(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut name = None;
    let mut kind = None;
    let mut stage = Stage::Idea;
    let mut lasting = None;
    let mut theme = None;
    let mut needs = Vec::new();
    let mut branch = None;
    let mut goal = String::new();
    let mut steps = Vec::new();
    let mut title = Vec::new();
    let mut args = Arguments::new("topic new", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "-n" | "--name" => name = Some(args.value(&option, inline)?),
                "-g" | "--goal" => goal = args.value(&option, inline)?,
                "-k" | "--kind" => {
                    let word = args.value(&option, inline)?;
                    kind = Some(word.parse::<Kind>().map_err(explain)?);
                }
                "-s" | "--stage" => {
                    stage = args.value(&option, inline)?.parse().map_err(explain)?;
                }
                "--lasting" | "--throw-away" => {
                    flag(&option, inline)?;
                    let said = option == "--lasting";
                    if lasting.is_some_and(|before| before != said) {
                        return Err(
                            "topic new takes one of --lasting and --throw-away, not both"
                                .to_owned(),
                        );
                    }
                    lasting = Some(said);
                }
                "-t" | "--theme" => theme = Some(a_theme(args.value(&option, inline)?)?),
                "--needs" => needs.push(a_need(&args.value(&option, inline)?)?),
                "-b" | "--branch" => branch = Some(a_branch(args.value(&option, inline)?)?),
                "--step" => steps.push(a_step(args.value(&option, inline)?)?),
                _ => return Err(args.unknown(&option)),
            },
            // A title that was not quoted is one all the same.
            Argument::Word(word) => title.push(word),
            Argument::End => title.extend(args.rest.by_ref()),
        }
    }
    let title = title.join(" ");
    if title.trim().is_empty() {
        return Err("topic new expects a title".to_owned());
    }
    Ok(TopicCommand::New {
        name,
        draft: Draft {
            title,
            kind,
            stage,
            lasting,
            theme,
            needs,
            branch,
            goal,
            steps,
        },
    })
}

fn parse_step(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut done = true;
    let mut text = None;
    let mut words = Vec::new();
    let mut args = Arguments::new("topic step", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "--undo" => {
                    flag(&option, inline)?;
                    done = false;
                }
                "--add" => text = Some(a_step(args.value(&option, inline)?)?),
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let mut words = words.into_iter();
    let topic = words
        .next()
        .ok_or("topic step expects a topic, then the numbers of its steps")?;
    let numbers: Vec<String> = words.collect();
    if let Some(text) = text {
        if !done || !numbers.is_empty() {
            return Err(
                "topic step --add expects a topic and the words of one step, in quotes".to_owned(),
            );
        }
        return Ok(TopicCommand::AddStep { topic, text });
    }
    if numbers.is_empty() {
        return Err(format!(
            "topic step expects the numbers of steps: `gypaete topic show {topic}` has them"
        ));
    }
    let steps = numbers
        .iter()
        .map(|number| {
            number
                .parse()
                .map_err(|_| format!("{number:?} is not the number of a step"))
        })
        .collect::<Result<_, _>>()?;
    Ok(TopicCommand::Step { topic, steps, done })
}

fn parse_needs(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut needed = true;
    let mut words = Vec::new();
    let mut args = Arguments::new("topic needs", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "--undo" => {
                    flag(&option, inline)?;
                    needed = false;
                }
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let mut words = words.into_iter();
    let topic = words.next();
    let others = words
        .map(|other| a_need(&other))
        .collect::<Result<Vec<_>, _>>()?;
    match topic {
        Some(topic) if !others.is_empty() => Ok(TopicCommand::Needs {
            topic,
            others,
            needed,
        }),
        _ => Err("topic needs expects a topic, then those it needs".to_owned()),
    }
}

fn parse_decide(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut decided = false;
    let mut document = None;
    let mut decision = Decision::default();
    let mut words = Vec::new();
    let mut args = Arguments::new("topic decide", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "--undo" => {
                    flag(&option, inline)?;
                    decided = true;
                }
                "--read" => document = Some(PathBuf::from(args.value(&option, inline)?)),
                "--changes" => decision.changes = args.value(&option, inline)?,
                "--recommended" => decision.recommended = args.value(&option, inline)?,
                "--refused" => decision.refused = args.value(&option, inline)?,
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let mut words = words.into_iter();
    let topic = words
        .next()
        .ok_or("topic decide expects a topic, then what is to be decided")?;
    // A question that was not quoted is one all the same.
    let question = words.collect::<Vec<_>>().join(" ");
    if decided {
        if document.is_some() || decision != Decision::default() {
            return Err("topic decide --undo expects a topic and a number, and no more".to_owned());
        }
        let number = match question.as_str() {
            "" => None,
            number => Some(number.parse().map_err(|_| {
                format!(
                    "{number:?} is not the number of a decision: `gypaete topic show {topic}` \
                     has them"
                )
            })?),
        };
        return Ok(TopicCommand::Decided { topic, number });
    }
    if question.trim().is_empty() {
        return Err("topic decide expects a topic, then what is to be decided".to_owned());
    }
    decision.question = question;
    Ok(TopicCommand::Decide {
        topic,
        decision,
        document,
    })
}

fn parse_try(args: Vec<String>) -> Result<TopicCommand, String> {
    let mut number = None;
    let mut new = Try::default();
    let mut words = Vec::new();
    let mut args = Arguments::new("topic try", args);
    while let Some(argument) = args.next() {
        match argument {
            Argument::Option(option, inline) => match option.as_str() {
                "--undo" => number = Some(args.value(&option, inline)?),
                "--open" => new.open = args.value(&option, inline)?,
                "--do" => new.act = args.value(&option, inline)?,
                "--expect" => new.expect = args.value(&option, inline)?,
                _ => return Err(args.unknown(&option)),
            },
            Argument::Word(word) => words.push(word),
            Argument::End => words.extend(args.rest.by_ref()),
        }
    }
    let mut words = words.into_iter();
    let topic = words
        .next()
        .ok_or("topic try expects a topic, then what is to be tried")?;
    new.title = words.collect::<Vec<_>>().join(" ");
    if let Some(number) = number {
        if new != Try::default() {
            return Err("topic try --undo expects a topic and a number, and no more".to_owned());
        }
        let number = number.parse().map_err(|_| {
            format!(
                "{number:?} is not the number of something to try: `gypaete topic show {topic}` \
                 has them"
            )
        })?;
        return Ok(TopicCommand::Tried { topic, number });
    }
    let is_missing = |text: &String| text.trim().is_empty();
    if [&new.title, &new.act, &new.expect]
        .into_iter()
        .any(is_missing)
    {
        return Err(
            "topic try expects a topic, a title, then --do and --expect: what to do, and what \
             happens when it works"
                .to_owned(),
        );
    }
    Ok(TopicCommand::Try { topic, new })
}

fn a_theme(theme: String) -> Result<String, String> {
    if theme.trim().is_empty() {
        return Err("a theme expects a word or two".to_owned());
    }
    Ok(theme)
}

/// A topic that another one needs, as it can be written in a file.
fn a_need(name: &str) -> Result<String, String> {
    let name = plain_name(name.trim_end_matches(','));
    if name.is_empty() || name.contains([',', '`', '/']) || name.contains(char::is_whitespace) {
        return Err(format!("{name:?} cannot be the name of a topic"));
    }
    Ok(name.to_owned())
}

/// A branch as it can be written in a file. Whether it exists is not asked:
/// it can be on another computer.
fn a_branch(branch: String) -> Result<String, String> {
    if branch.is_empty() || branch.starts_with('-') || branch.contains(char::is_whitespace) {
        return Err(format!("{branch:?} cannot be the name of a branch"));
    }
    Ok(branch)
}

fn a_step(text: String) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("a step expects what is to be done".to_owned());
    }
    Ok(text)
}

/// The working tree a command is typed in.
struct Here {
    top: PathBuf,
    topics: Topics,
    /// `None` when it is on no branch.
    branch: Option<String>,
    /// It is the main working tree.
    is_main: bool,
}

impl Here {
    fn find() -> Result<Self, String> {
        let cannot = |error| format!("cannot tell which directory this is: {error}");
        let directory = std::env::current_dir().map_err(cannot)?;
        let worktrees = GitCli::default().worktrees(&directory).map_err(explain)?;
        let directory = directory.canonicalize().map_err(cannot)?;
        // One worktree can be in another: the deepest is the one.
        let here = worktrees
            .into_iter()
            .enumerate()
            .filter(|(_, worktree)| !worktree.bare)
            .filter_map(|(at, tree)| Some((tree.path.canonicalize().ok()?, tree.branch, at == 0)))
            .filter(|(path, ..)| directory.starts_with(path))
            .max_by_key(|(path, ..)| path.components().count());
        let (top, branch, is_main) = here.ok_or("this is not in the files of a repository")?;
        Ok(Self {
            topics: Topics::of(&top),
            top,
            branch,
            is_main,
        })
    }

    /// A document given as one types it, from the top of the working tree.
    fn document(&self, typed: &Path) -> Result<String, String> {
        let shown = typed.display();
        let found = typed
            .canonicalize()
            .map_err(|error| format!("cannot read {shown}: {error}"))?;
        let inside = found.strip_prefix(&self.top).ok();
        let inside = inside.filter(|_| found.is_file()).and_then(Path::to_str);
        inside
            .map(str::to_owned)
            .ok_or_else(|| format!("{shown} is not a file of this repository"))
    }

    /// Why the owner is not shown all that a topic has them decide, as it is
    /// written here.
    fn why_not_seen(&self, name: &str, topic: &Topic) -> Vec<String> {
        let mut why = Vec::new();
        match self.branch.as_deref() {
            _ if self.is_main => {}
            None => why.push(
                "no branch is checked out here: the decision is seen once it is merged".to_owned(),
            ),
            Some(branch) if !roadmap::is_tied(name, branch, [topic]) => why.push(format!(
                "this branch is not tied to {name}: the decision is seen once it is merged, or \
                 once `gypaete topic branch {name}` ties it"
            )),
            Some(_) => {}
        }
        let count = topic.decisions().len();
        if count > LINES_TOLD {
            why.push(format!(
                "{name} has {count} decisions, and the first {LINES_TOLD} are shown: the others \
                 come as those are decided"
            ));
        }
        why
    }

    /// What is wrong with the documents of what is to be decided.
    fn without_document(&self, topic: &Topic) -> Vec<Problem> {
        let decisions = topic.decisions().iter().enumerate();
        let missing = decisions.filter_map(|(nth, decision)| {
            let document = decision.document.as_deref()?;
            // It was made sure of when it was read; this is a second look.
            let is_plain = Path::new(document)
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            let is_there = is_plain && self.top.join(document).is_file();
            (!is_there).then(|| Problem {
                line: topic.decision_line(nth),
                what: format!("the document of this decision, {document}, is not there"),
            })
        });
        missing.collect()
    }

    fn read(&self, name: &str) -> Result<Topic, String> {
        self.topics.read(name).map_err(|error| match error {
            TopicsError::Missing(_) => {
                format!("{error}: `gypaete topic list --all` has those there are")
            }
            _ => explain(error),
        })
    }

    /// Changes a topic, writes it and says where it stands.
    fn change(
        &self,
        name: &str,
        change: impl FnOnce(&mut Topic) -> Result<(), String>,
    ) -> Result<(), String> {
        let name = plain_name(name);
        // Another agent may change it at the same moment.
        let held = self.topics.hold().map_err(explain)?;
        let mut topic = self.read(name)?;
        let before = topic.clone();
        change(&mut topic)?;
        if topic != before {
            held.write(name, &topic).map_err(explain)?;
        }
        drop(held);
        print(&standing(name, &topic));
        remarks(self, name, &topic);
        Ok(())
    }
}

/// The name of a topic, given as it is or as that of its file.
fn plain_name(name: &str) -> &str {
    let name = name.rsplit_once('/').map_or(name, |(folder, file)| {
        if folder.ends_with(DIRECTORY) {
            file
        } else {
            name
        }
    });
    name.strip_suffix(".md").unwrap_or(name)
}

/// Where a file is, from the top of the working tree.
fn file(name: &str) -> String {
    format!("{DIRECTORY}/{name}.md")
}

/// Where a topic stands, in one line.
fn standing(name: &str, topic: &Topic) -> String {
    let stage = match topic.stage_as_written() {
        "" => "no stage",
        stage => stage,
    };
    match progress(topic) {
        Some(steps) => format!("{name}: {stage}, {steps} steps"),
        None => format!("{name}: {stage}"),
    }
}

/// How many steps are done, if there are any.
fn progress(topic: &Topic) -> Option<String> {
    let steps = topic.steps().len();
    (steps > 0).then(|| format!("{} of {steps}", topic.done()))
}

/// Says what is to be corrected in a file that was just written, and in what
/// it needs of the others.
fn remarks(here: &Here, name: &str, topic: &Topic) {
    for problem in topic.problems().iter().chain(&here.without_document(topic)) {
        say(&format!("note: {}: {problem}", file(name)));
    }
    let entries = here.topics.list().unwrap_or_default();
    for (of, problem) in roadmap::problems(&entries) {
        if of == name {
            say(&format!("note: {}: {problem}", file(name)));
        }
    }
}

/// Where the topics of a folder stand together, as its files say it.
fn together(entries: &[Entry]) -> Roadmap {
    let known: Vec<Known> = entries
        .iter()
        .filter_map(|entry| {
            let topic = entry.topic.as_ref().ok()?;
            Some(Known::in_main(entry.name.as_str(), topic.clone()))
        })
        .collect();
    Roadmap::new(&known, &HashMap::new())
}

pub(crate) fn run(command: TopicCommand) -> Result<ExitCode, String> {
    if command == TopicCommand::Help {
        print(HELP.trim_end());
        return Ok(ExitCode::SUCCESS);
    }
    let here = Here::find()?;
    match command {
        TopicCommand::Help => {}
        TopicCommand::List { all } => list(&here, all)?,
        TopicCommand::Show(name) => show(&here, name)?,
        TopicCommand::New { name, draft } => {
            let name = match name {
                Some(name) => name,
                None => name_of(&draft.title).ok_or(
                    "no name can be made from this title: give one with --name, such as \
                     \"project-page\"",
                )?,
            };
            let topic = Topic::new(&draft);
            here.topics.create(&name, &topic).map_err(explain)?;
            print(&file(&name));
            remarks(&here, &name, &topic);
        }
        TopicCommand::Stage { topic, stage } => {
            here.change(&topic, |topic| {
                topic.set_stage(stage);
                Ok(())
            })?;
            let name = plain_name(&topic);
            if stage == Stage::Trial && here.read(name)?.tries().is_empty() {
                say(&format!(
                    "note: {name} does not say what its owner has to try: `gypaete topic try \
                     {name} \"<title>\" --do <text> --expect <text>` does"
                ));
            }
        }
        TopicCommand::Step { topic, steps, done } => here.change(&topic, |topic| {
            // All of them or none: the file is written once.
            steps
                .iter()
                .try_for_each(|step| topic.set_step(*step, done).map_err(explain))
        })?,
        TopicCommand::AddStep { topic, text } => here.change(&topic, |topic| {
            topic.add_step(&text);
            Ok(())
        })?,
        TopicCommand::Theme { topic, theme } => here.change(&topic, |topic| {
            topic.set_theme(&theme);
            Ok(())
        })?,
        TopicCommand::Needs {
            topic,
            others,
            needed,
        } => {
            let name = plain_name(&topic).to_owned();
            if needed && others.contains(&name) {
                return Err(format!("the topic {name} cannot need itself"));
            }
            here.change(&topic, |topic| {
                for other in &others {
                    if needed {
                        // A new line that names nothing is a slip.
                        if let Err(TopicsError::Missing(_)) = here.topics.read(other) {
                            here.read(other)?;
                        }
                        topic.add_need(other);
                    } else if !topic.remove_need(other) {
                        return Err(format!("{name} does not need {other}"));
                    }
                }
                Ok(())
            })?;
        }
        TopicCommand::Branch { topic, branch } => {
            let branch = branch
                .or_else(|| here.branch.clone())
                .ok_or("no branch is checked out here: name the one that is meant")?;
            here.change(&topic, |topic| {
                topic.add_branch(&branch);
                Ok(())
            })?;
        }
        TopicCommand::Decide {
            topic,
            mut decision,
            document,
        } => {
            let document = document.map(|document| here.document(&document));
            if let Some(document) = document.transpose()? {
                decision.document = Some(document);
            }
            here.change(&topic, |topic| {
                topic.add_decision(&decision);
                Ok(())
            })?;
            let name = plain_name(&topic);
            for why in here.why_not_seen(name, &here.read(name)?) {
                say(&format!("note: {why}"));
            }
        }
        TopicCommand::Decided { topic, number } => {
            let name = plain_name(&topic).to_owned();
            here.change(&topic, |topic| {
                let last = topic.decisions().len();
                let number = match number {
                    None if last > 1 => {
                        return Err(format!(
                            "{name} waits for {last} decisions: say which one is taken, by its \
                             number in `gypaete topic show {name}`"
                        ));
                    }
                    number => number.unwrap_or(1),
                };
                let taken = topic.remove_decision(number);
                taken.map(|_| ()).ok_or_else(|| match last {
                    0 => format!("{name} waits for no decision"),
                    _ => format!("{name} has no decision {number}: they go from 1 to {last}"),
                })
            })?;
        }
        TopicCommand::Try { topic, new } => here.change(&topic, |topic| {
            topic.add_try(&new);
            Ok(())
        })?,
        TopicCommand::Tried { topic, number } => {
            let name = plain_name(&topic).to_owned();
            here.change(&topic, |topic| {
                let last = topic.tries().len();
                let gone = topic.remove_try(number);
                gone.map(|_| ()).ok_or_else(|| match last {
                    0 => format!("{name} has nothing to try"),
                    _ => format!("{name} has nothing to try {number}: they go from 1 to {last}"),
                })
            })?;
        }
        TopicCommand::Check(names) => return check(&here, &names),
    }
    Ok(ExitCode::SUCCESS)
}

fn list(here: &Here, all: bool) -> Result<(), String> {
    let mut entries = here.topics.list().map_err(explain)?;
    if entries.is_empty() {
        say("No topic. `gypaete topic --help` says what they are and how one is written.");
        return Ok(());
    }
    let together = together(&entries);
    let finished = |entry: &Entry| {
        let stage = entry.topic.as_ref().ok().and_then(Topic::stage);
        stage.is_some_and(Stage::is_finished)
    };
    let hidden = entries.iter().filter(|entry| finished(entry)).count();
    if !all {
        entries.retain(|entry| !finished(entry));
    }
    entries.sort_by_key(|entry| rank(entry.topic.as_ref().ok().and_then(Topic::stage)));
    let current = here
        .branch
        .as_deref()
        .map(|branch| on(&entries, branch))
        .unwrap_or_default();
    let mut rows = vec![
        [
            "TOPIC", "STAGE", "STEPS", "MISSING", "THEME", "KIND", "LASTS", "TITLE",
        ]
        .map(str::to_owned),
    ];
    for entry in &entries {
        let dash = || "-".to_owned();
        rows.push(match &entry.topic {
            Ok(topic) => [
                // As git marks the branch that is checked out.
                if current.contains(&entry.name.as_str()) {
                    format!("{} *", entry.name)
                } else {
                    entry.name.clone()
                },
                match topic.stage_as_written() {
                    "" => dash(),
                    stage => stage.to_owned(),
                },
                progress(topic).unwrap_or_else(dash),
                match together.find(&entry.name).map(|at| &together.topics[at]) {
                    Some(topic) if !topic.missing.is_empty() => topic.missing.len().to_string(),
                    _ => dash(),
                },
                topic.theme().map_or_else(dash, str::to_owned),
                topic.kind().map_or_else(dash, |kind| kind.to_string()),
                topic
                    .lasting()
                    .map_or_else(dash, |yes| if yes { "yes" } else { "no" }.to_owned()),
                topic.title().to_owned(),
            ],
            Err(_) => [
                entry.name.clone(),
                "?".to_owned(),
                dash(),
                dash(),
                dash(),
                dash(),
                dash(),
                "cannot be read".to_owned(),
            ],
        });
    }
    if !entries.is_empty() {
        print(columns(&rows).trim_end());
    }
    if !current.is_empty() {
        say("* the branch checked out here works on it");
    }
    if hidden > 0 && !all {
        say(&format!(
            "{hidden} finished: `gypaete topic list --all` shows them too"
        ));
    }
    let wrong = entries
        .iter()
        .filter(|entry| {
            let topic = entry.topic.as_ref();
            topic.map_or(true, |topic| !topic.problems().is_empty())
        })
        .count();
    if wrong > 0 {
        let files = if wrong == 1 { "file has" } else { "files have" };
        say(&format!(
            "note: {wrong} {files} something to correct: `gypaete topic check` says what"
        ));
    }
    Ok(())
}

/// The order of a list: what cannot be read first, then what is the furthest
/// on its way, then what waits and what is finished.
fn rank(stage: Option<Stage>) -> usize {
    match stage {
        None => 0,
        Some(Stage::Trial) => 1,
        Some(Stage::Development) => 2,
        Some(Stage::Prototype) => 3,
        Some(Stage::Design) => 4,
        Some(Stage::Idea) => 5,
        Some(Stage::Paused) => 6,
        Some(Stage::Shipped) => 7,
        Some(Stage::Dropped) => 8,
    }
}

fn show(here: &Here, name: Option<String>) -> Result<(), String> {
    let name = match name {
        Some(name) => plain_name(&name).to_owned(),
        None => {
            let branch = here
                .branch
                .as_deref()
                .ok_or("no branch is checked out here: name a topic")?;
            let entries = here.topics.list().map_err(explain)?;
            match on(&entries, branch).as_slice() {
                [] => {
                    return Err(format!(
                        "no topic is tied to the branch {branch}: `gypaete topic list` has those \
                         there are, and `gypaete topic branch <topic>` ties one"
                    ));
                }
                [one] => (*one).to_owned(),
                several => {
                    return Err(format!(
                        "the branch {branch} works on several topics: name one of {}",
                        several.join(", ")
                    ));
                }
            }
        }
    };
    let topic = here.read(&name)?;
    let mut shown = format!("{}\n", file(&name));
    if let Some(steps) = progress(&topic) {
        shown.push_str(&format!("{steps} steps\n"));
    }
    for (nth, decision) in topic.decisions().iter().enumerate() {
        shown.push_str(&format!("to decide, {}: {}\n", nth + 1, decision.question));
    }
    for (nth, one) in topic.tries().iter().enumerate() {
        shown.push_str(&format!("to try, {}: {}\n", nth + 1, one.title));
    }
    let entries = here.topics.list().map_err(explain)?;
    shown.push_str(&among_the_others(&together(&entries), &name));
    shown.push('\n');
    for (step, line) in topic.lines() {
        match step {
            // Its number, which is what `topic step` is given, in the place
            // of the mark of the list.
            Some(number) => {
                let line = line.trim_start().trim_start_matches(['-', '*', '+']);
                shown.push_str(&format!("{number}.{line}\n"));
            }
            None => {
                shown.push_str(line);
                shown.push('\n');
            }
        }
    }
    print(shown.trim_end());
    remarks(here, &name, &topic);
    Ok(())
}

/// What is missing before a topic, in the order to do it in, and what it
/// opens the way to, a line for each.
fn among_the_others(roadmap: &Roadmap, name: &str) -> String {
    let Some(topic) = roadmap.find(name).map(|at| &roadmap.topics[at]) else {
        return String::new();
    };
    let named = |topics: &[usize]| {
        let names = topics.iter().map(|at| {
            let topic = &roadmap.topics[*at];
            match topic.state {
                // It will not come by itself.
                State::Paused => format!("{} (paused)", topic.name),
                State::Dropped => format!("{} (dropped)", topic.name),
                _ => topic.name.clone(),
            }
        });
        names.collect::<Vec<_>>().join(", ")
    };
    let mut said = String::new();
    if !topic.missing.is_empty() {
        let missing = named(&topic.missing);
        said.push_str(&format!("to finish first, in this order: {missing}\n"));
    }
    if !topic.without_a_file.is_empty() {
        let gone = topic.without_a_file.join(", ");
        said.push_str(&format!("taken as done, without a file: {gone}\n"));
    }
    if !topic.opens.is_empty() {
        said.push_str(&format!("opens the way to: {}\n", named(&topic.opens)));
    }
    said
}

fn check(here: &Here, names: &[String]) -> Result<ExitCode, String> {
    let all = here.topics.list().map_err(explain)?;
    let together = roadmap::problems(&all);
    let entries = if names.is_empty() {
        all
    } else {
        let mut entries = Vec::new();
        for name in names {
            let name = plain_name(name).to_owned();
            let topic = here.topics.read(&name);
            entries.push(Entry { name, topic });
        }
        entries
    };
    let mut wrong = false;
    for entry in &entries {
        match &entry.topic {
            Ok(topic) => {
                let without = here.without_document(topic);
                for problem in topic.problems().iter().chain(&without) {
                    print(&format!("{}: {problem}", file(&entry.name)));
                    wrong = true;
                }
                for (_, problem) in together.iter().filter(|(name, _)| *name == entry.name) {
                    print(&format!("{}: {problem}", file(&entry.name)));
                    wrong = true;
                }
            }
            Err(error) => {
                print(&explain(error));
                wrong = true;
            }
        }
    }
    if wrong {
        return Ok(ExitCode::FAILURE);
    }
    say(&match entries.len() {
        0 => "No topic.".to_owned(),
        1 => "1 topic, nothing to correct.".to_owned(),
        count => format!("{count} topics, nothing to correct."),
    });
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<TopicCommand, String> {
        parse(words.iter().map(|word| (*word).to_owned()).collect())
    }

    #[test]
    fn the_commands_of_topics_are_recognised() {
        for words in [&[][..], &["--help"], &["help"], &["new", "A", "-h"]] {
            assert_eq!(parse_words(words), Ok(TopicCommand::Help), "{words:?}");
        }
        assert_eq!(
            parse_words(&["list"]),
            Ok(TopicCommand::List { all: false })
        );
        assert_eq!(
            parse_words(&["ls", "--all"]),
            Ok(TopicCommand::List { all: true })
        );
        assert_eq!(
            parse_words(&[
                "decide",
                "page",
                "Which",
                "first?",
                "--read",
                "a.md",
                "--changes=All"
            ]),
            Ok(TopicCommand::Decide {
                topic: "page".to_owned(),
                decision: Decision {
                    question: "Which first?".to_owned(),
                    changes: "All".to_owned(),
                    ..Decision::default()
                },
                document: Some(PathBuf::from("a.md")),
            })
        );
        assert_eq!(
            parse_words(&[
                "try",
                "page",
                "Open",
                "it",
                "--do",
                "Click",
                "--expect=It opens"
            ]),
            Ok(TopicCommand::Try {
                topic: "page".to_owned(),
                new: Try {
                    title: "Open it".to_owned(),
                    open: String::new(),
                    act: "Click".to_owned(),
                    expect: "It opens".to_owned(),
                },
            })
        );
        assert_eq!(
            parse_words(&["try", "page", "--undo", "2"]),
            Ok(TopicCommand::Tried {
                topic: "page".to_owned(),
                number: 2,
            })
        );
        for wrong in [
            &["try", "page", "Open it"][..],
            &["try", "page", "More", "--undo", "2"],
            &["try", "page", "--undo", "two"],
        ] {
            assert!(parse_words(wrong).is_err(), "{wrong:?}");
        }
        for (words, number) in [
            (&["decide", "page", "--undo"][..], None),
            (&["decide", "page", "--undo", "2"], Some(2)),
        ] {
            let topic = "page".to_owned();
            assert_eq!(
                parse_words(words),
                Ok(TopicCommand::Decided { topic, number })
            );
        }
        assert_eq!(parse_words(&["show"]), Ok(TopicCommand::Show(None)));
        assert_eq!(
            parse_words(&["stage", "page", "Trial"]),
            Ok(TopicCommand::Stage {
                topic: "page".to_owned(),
                stage: Stage::Trial,
            })
        );
        assert_eq!(
            parse_words(&["step", "page", "2", "3", "--undo"]),
            Ok(TopicCommand::Step {
                topic: "page".to_owned(),
                steps: vec![2, 3],
                done: false,
            })
        );
        assert_eq!(
            parse_words(&["step", "page", "--add", "Try it"]),
            Ok(TopicCommand::AddStep {
                topic: "page".to_owned(),
                text: "Try it".to_owned(),
            })
        );
        assert_eq!(
            parse_words(&["branch", "page", "feat/page"]),
            Ok(TopicCommand::Branch {
                topic: "page".to_owned(),
                branch: Some("feat/page".to_owned()),
            })
        );
        assert_eq!(
            parse_words(&["check", "page"]),
            Ok(TopicCommand::Check(vec!["page".to_owned()]))
        );
        assert_eq!(
            parse_words(&["theme", "page", "The", "window"]),
            Ok(TopicCommand::Theme {
                topic: "page".to_owned(),
                theme: "The window".to_owned(),
            })
        );
        assert_eq!(
            parse_words(&["needs", "page", "topics,", "link.md", "--undo"]),
            Ok(TopicCommand::Needs {
                topic: "page".to_owned(),
                others: vec!["topics".to_owned(), "link".to_owned()],
                needed: false,
            })
        );
        for words in [
            &["drop"][..],
            &["theme", "page"],
            &["theme"],
            &["needs", "page"],
            &["needs", "page", "a b"],
            &["list", "page"],
            &["show", "a", "b"],
            &["show", "--all"],
            &["stage", "page"],
            &["stage", "page", "review"],
            &["step"],
            &["step", "page"],
            &["step", "page", "two"],
            &["step", "page", "-1"],
            &["step", "page", "1", "--add", "Try"],
            &["step", "page", "--add", " "],
            &["branch", "page", "a b"],
            &["branch"],
        ] {
            assert!(parse_words(words).is_err(), "{words:?}");
        }
    }

    #[test]
    fn a_new_topic_takes_what_is_known_of_it() {
        assert_eq!(
            parse_words(&[
                "new",
                "The",
                "page",
                "-k",
                "look",
                "--stage=design",
                "--throw-away",
                "-t",
                "The window",
                "--needs",
                "topics",
                "--needs=link",
                "--step",
                "Draw",
                "--step",
                "Choose",
                "-g",
                "See it.",
                "-b",
                "home",
                "-n",
                "page",
            ]),
            Ok(TopicCommand::New {
                name: Some("page".to_owned()),
                draft: Draft {
                    title: "The page".to_owned(),
                    kind: Some(Kind::Look),
                    stage: Stage::Design,
                    lasting: Some(false),
                    theme: Some("The window".to_owned()),
                    needs: vec!["topics".to_owned(), "link".to_owned()],
                    branch: Some("home".to_owned()),
                    goal: "See it.".to_owned(),
                    steps: vec!["Draw".to_owned(), "Choose".to_owned()],
                },
            })
        );
        for words in [
            &["new"][..],
            &["new", " "],
            &["new", "A", "--lasting", "--throw-away"],
            &["new", "A", "--kind", "design"],
            &["new", "A", "--stage"],
            &["new", "A", "--owner", "me"],
        ] {
            assert!(parse_words(words).is_err(), "{words:?}");
        }
    }

    #[test]
    fn a_topic_is_named_by_its_file_too() {
        for name in [
            "page",
            "page.md",
            ".gypaete/topics/page.md",
            "/x/.gypaete/topics/page.md",
        ] {
            assert_eq!(plain_name(name), "page");
        }
        // Another path is no topic, and is refused as it was given.
        assert_eq!(plain_name("docs/page.md"), "docs/page");
    }
}
