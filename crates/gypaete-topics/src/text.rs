//! What the file of one topic says, and how it is changed.
//!
//! A file is written by hand as much as by Gypaete. So it is always read,
//! whatever is in it: what cannot be made out is a [`Problem`] with its line.
//! A change is made to the text itself, on the line it is about, and the rest
//! stays to the byte.

use std::fmt;
use std::ops::Range;

use crate::decision::Decision;
use crate::trial::{self, Tries, Try};
use crate::words::{Kind, Stage, is};

/// The heading a check list gets when a file has none.
const STEPS_HEADING: &str = "Steps";

/// What starts the file for some editors, and is not part of its text.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// One step of a topic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub done: bool,
    pub text: String,
}

/// Something to correct in a file, in words for whoever wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The line it is on, from 1; `None` when it is about the whole file.
    pub line: Option<usize>,
    pub what: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.what),
            None => f.write_str(&self.what),
        }
    }
}

/// A step that the topic does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoSuchStep {
    #[error("the topic has no step")]
    None,
    #[error("the topic has no step {number}: they go from 1 to {last}")]
    Beyond { number: usize, last: usize },
}

/// What a new topic starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub kind: Option<Kind>,
    pub stage: Stage,
    /// Whether it is meant to last; `None` when nobody said.
    pub lasting: Option<bool>,
    /// Which part of the project it is about, if anyone said.
    pub theme: Option<String>,
    /// The topics it needs, by name.
    pub needs: Vec<String>,
    pub branch: Option<String>,
    /// What it is for. Empty when it is still to be written.
    pub goal: String,
    pub steps: Vec<String>,
}

/// What a file says of a topic, with its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    text: String,
    read: Read,
}

/// What was made out of the text. The lines are counted from 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Read {
    title: String,
    title_line: Option<usize>,
    fields: Vec<Field>,
    kind: Option<Kind>,
    stage: Option<Stage>,
    lasting: Option<bool>,
    theme: Option<String>,
    needs: Vec<String>,
    branches: Vec<String>,
    decisions: Vec<Decision>,
    goal: String,
    steps: Vec<Step>,
    step_lines: Vec<usize>,
    /// The heading that is there for the steps.
    steps_heading: Option<usize>,
    tries: Tries,
    problems: Vec<Problem>,
}

/// A line `- Name: value` under the title.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Field {
    name: Name,
    value: String,
    /// The line, and those that go on with it.
    lines: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Name {
    Kind,
    Stage,
    Lasting,
    Theme,
    Needs,
    Branch,
    Decide,
    /// One that is not ours: it is kept, and nothing is made of it.
    Other,
}

impl Name {
    /// The names as they are written.
    const KNOWN: [(&str, Self); 7] = [
        ("Kind", Self::Kind),
        ("Stage", Self::Stage),
        ("Meant to last", Self::Lasting),
        ("Theme", Self::Theme),
        ("Needs", Self::Needs),
        ("Branch", Self::Branch),
        ("Decide", Self::Decide),
    ];

    fn of(written: &str) -> Self {
        let known = Self::KNOWN.iter().find(|(word, _)| is(written, word));
        known.map_or(Self::Other, |(_, name)| *name)
    }

    fn word(self) -> &'static str {
        let known = Self::KNOWN.iter().find(|(_, name)| *name == self);
        known.map_or("", |(word, _)| word)
    }

    /// Whether its value is a list, which can be on several lines.
    fn is_list(self) -> bool {
        matches!(self, Self::Needs | Self::Branch)
    }

    /// Whether it can be there several times.
    fn is_repeated(self) -> bool {
        self.is_list() || matches!(self, Self::Decide | Self::Other)
    }
}

impl Topic {
    /// Reads the text of a file. There is always something to make of it:
    /// what is wrong is in [`Topic::problems`].
    #[must_use]
    pub fn read(text: impl Into<String>) -> Self {
        let text = text.into();
        let read = read(&text);
        Self { text, read }
    }

    /// The file of a topic that starts.
    #[must_use]
    pub fn new(draft: &Draft) -> Self {
        let mut text = format!("# {}\n\n", one_line(&draft.title));
        let mut field = |name: Name, value: &str| {
            text.push_str(&format!("- {}: {value}\n", name.word()));
        };
        if let Some(kind) = draft.kind {
            field(Name::Kind, kind.word());
        }
        field(Name::Stage, draft.stage.word());
        if let Some(lasting) = draft.lasting {
            field(Name::Lasting, yes_or_no(lasting));
        }
        if let Some(theme) = &draft.theme {
            field(Name::Theme, &one_line(theme));
        }
        if !draft.needs.is_empty() {
            field(Name::Needs, &draft.needs.join(", "));
        }
        if let Some(branch) = &draft.branch {
            field(Name::Branch, branch);
        }
        let goal = draft.goal.trim();
        if !goal.is_empty() {
            text.push_str(&format!("\n{goal}\n"));
        }
        let mut topic = Self::read(text);
        for step in &draft.steps {
            topic.add_step(step);
        }
        topic
    }

    /// The whole file.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Empty when the file has none.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.read.title
    }

    #[must_use]
    pub fn kind(&self) -> Option<Kind> {
        self.read.kind
    }

    /// `None` when the file has none, or one that is not known here: see
    /// [`Topic::stage_as_written`].
    #[must_use]
    pub fn stage(&self) -> Option<Stage> {
        self.read.stage
    }

    /// What the file has for its stage, even if it is none of ours.
    #[must_use]
    pub fn stage_as_written(&self) -> &str {
        self.field(Name::Stage)
            .map_or("", |field| field.value.as_str())
    }

    /// Whether the topic is meant to last, or `None` when nobody said.
    #[must_use]
    pub fn lasting(&self) -> Option<bool> {
        self.read.lasting
    }

    /// Which part of the project it is about, in the words of the project.
    #[must_use]
    pub fn theme(&self) -> Option<&str> {
        self.read.theme.as_deref()
    }

    /// The topics it needs before it can be done, by name, in the order they
    /// are written.
    #[must_use]
    pub fn needs(&self) -> &[String] {
        &self.read.needs
    }

    /// The line its needs are on, from 1.
    #[must_use]
    pub fn needs_line(&self) -> Option<usize> {
        Some(self.field(Name::Needs)?.lines.start + 1)
    }

    /// The branches the file says work on it.
    #[must_use]
    pub fn branches(&self) -> &[String] {
        &self.read.branches
    }

    /// What its owner has to decide, in the order of the file.
    #[must_use]
    pub fn decisions(&self) -> &[Decision] {
        &self.read.decisions
    }

    /// The line a decision is on, from 1.
    #[must_use]
    pub fn decision_line(&self, nth: usize) -> Option<usize> {
        Some(self.decision_fields().nth(nth)?.lines.start + 1)
    }

    fn decision_fields(&self) -> impl Iterator<Item = &Field> {
        let fields = self.read.fields.iter();
        fields.filter(|field| field.name == Name::Decide)
    }

    /// What it is for: the text between the lines under the title and the
    /// first heading or step.
    #[must_use]
    pub fn goal(&self) -> &str {
        &self.read.goal
    }

    #[must_use]
    pub fn steps(&self) -> &[Step] {
        &self.read.steps
    }

    /// How many steps are done.
    #[must_use]
    pub fn done(&self) -> usize {
        self.read.steps.iter().filter(|step| step.done).count()
    }

    /// What its owner has to try once it is in trial, in the order of the
    /// file.
    #[must_use]
    pub fn tries(&self) -> &[Try] {
        &self.read.tries.list
    }

    /// The text after what it is for, from its first heading, without its
    /// steps and the heading that is there for them, whatever its language,
    /// nor what there is to try.
    #[must_use]
    pub fn rest(&self) -> String {
        let mut kept: Vec<&str> = Vec::new();
        let mut started = false;
        let mut in_step = false;
        // The heading that has had nothing but steps under it so far.
        let mut only_steps: Option<usize> = None;
        let mut last_heading: Option<usize> = None;
        let to_try = self.lines_to_try();
        for (at, line) in self.text.lines().enumerate() {
            if to_try.iter().any(|lines| lines.contains(&at)) {
                in_step = false;
                continue;
            }
            if self.read.step_lines.contains(&at) {
                (started, in_step) = (true, true);
                only_steps = only_steps.or(last_heading.take());
                continue;
            }
            // The details of a step go with it.
            in_step = in_step && line.starts_with([' ', '\t']) && !line.trim().is_empty();
            if in_step || Some(at) == self.read.title_line {
                continue;
            }
            let is_heading = line.starts_with('#');
            started = started || is_heading;
            if !started {
                continue;
            }
            if is_heading {
                if let Some(heading) = only_steps.take() {
                    kept.truncate(heading);
                }
                last_heading = Some(kept.len());
            } else if !line.trim().is_empty() {
                (only_steps, last_heading) = (None, None);
            }
            if Some(at) == self.read.steps_heading {
                last_heading = None;
                continue;
            }
            kept.push(line);
        }
        if let Some(heading) = only_steps {
            kept.truncate(heading);
        }
        kept.join("\n").trim().to_owned()
    }

    /// The lines that only say what there is to try: all those under its
    /// heading, and the heading too, unless something else is written there.
    fn lines_to_try(&self) -> Vec<Range<usize>> {
        let tries = &self.read.tries;
        match (&tries.section, tries.lines.first()) {
            (Some(section), Some(first)) => {
                let lines: Vec<&str> = self.text.lines().collect();
                let before = &lines[section.start + 1..first.start];
                if before.iter().all(|line| line.trim().is_empty()) {
                    vec![section.clone()]
                } else {
                    tries.lines.clone()
                }
            }
            _ => Vec::new(),
        }
    }

    /// What there is to correct in the file, in the order of its lines.
    #[must_use]
    pub fn problems(&self) -> &[Problem] {
        &self.read.problems
    }

    /// The lines of the file, each with the number of the step it is, if it
    /// is one, from 1.
    pub fn lines(&self) -> impl Iterator<Item = (Option<usize>, &str)> {
        self.text.lines().enumerate().map(|(at, line)| {
            let step = self.read.step_lines.iter().position(|line| *line == at);
            (step.map(|step| step + 1), line)
        })
    }

    pub fn set_stage(&mut self, stage: Stage) {
        self.set_field(Name::Stage, stage.word());
    }

    pub fn set_theme(&mut self, theme: &str) {
        self.set_field(Name::Theme, &one_line(theme));
    }

    /// Says that it needs this topic too. Nothing changes when the file says
    /// so already.
    pub fn add_need(&mut self, name: &str) {
        let mut needs = self.read.needs.clone();
        if !needs.iter().any(|known| known == name) {
            needs.push(name.to_owned());
            self.set_needs(&needs);
        }
    }

    /// Says that it does not need this topic. Returns whether it did.
    pub fn remove_need(&mut self, name: &str) -> bool {
        let mut needs = self.read.needs.clone();
        needs.retain(|known| known != name);
        let did = needs.len() < self.read.needs.len();
        if did {
            self.set_needs(&needs);
        }
        did
    }

    /// Writes them all on one line, where the first ones were.
    fn set_needs(&mut self, needs: &[String]) {
        let mut lines = self.split();
        let theirs = self.read.fields.iter().filter(|f| f.name == Name::Needs);
        let theirs: Vec<Range<usize>> = theirs.map(|field| field.lines.clone()).collect();
        // From the last one: those before keep their place.
        for (nth, at) in theirs.iter().enumerate().rev() {
            let kept = usize::from(nth == 0 && !needs.is_empty());
            lines.drain(at.start + kept..at.end);
        }
        self.replace(lines);
        if !needs.is_empty() {
            self.set_field(Name::Needs, &needs.join(", "));
        }
    }

    /// Says that a branch works on the topic. Nothing changes when the file
    /// says so already.
    pub fn add_branch(&mut self, branch: &str) {
        if self.read.branches.iter().any(|known| known == branch) {
            return;
        }
        let mut lines = self.split();
        match self.read.fields.iter().rfind(|f| f.name == Name::Branch) {
            Some(last) => insert(
                &mut lines,
                last.lines.end,
                &[&format!("- Branch: {branch}")],
            ),
            None => self.insert_field(&mut lines, Name::Branch, branch),
        }
        self.replace(lines);
    }

    /// Says that the owner has something to decide, after what is there
    /// already. A question that is there is written again, as it is now.
    pub fn add_decision(&mut self, decision: &Decision) {
        let new = decision.lines();
        let new: Vec<&str> = new.iter().map(String::as_str).collect();
        // As it will be read, whatever it was given with.
        let question = Self::read(new.join("\n")).read.decisions;
        let question = question.first().map(|decision| decision.question.clone());
        let known = self.read.decisions.iter();
        let known = known
            .map(|decision| Some(decision.question.clone()))
            .position(|known| known == question);
        let mut lines = self.split();
        if let Some(field) = known.and_then(|nth| self.decision_fields().nth(nth)) {
            let at = field.lines.clone();
            insert(&mut lines, at.end, &new);
            lines.drain(at);
        } else if let Some(last) = self.read.fields.last() {
            insert(&mut lines, last.lines.end, &new);
        } else {
            // Under the title, with what is around it, then its details.
            let value = new[0].split_once(": ").map_or("", |(_, value)| value);
            self.insert_field(&mut lines, Name::Decide, value);
            self.replace(lines);
            lines = self.split();
            let end = self.decision_fields().next().map(|field| field.lines.end);
            insert(&mut lines, end.unwrap_or(0), &new[1..]);
        }
        self.replace(lines);
    }

    /// Takes out a decision, by its number from 1, once it is taken. Returns
    /// it, or nothing when there is none of that number.
    pub fn remove_decision(&mut self, number: usize) -> Option<Decision> {
        let nth = number.checked_sub(1)?;
        let decision = self.read.decisions.get(nth)?.clone();
        let at = self.decision_fields().nth(nth)?.lines.clone();
        let mut lines = self.split();
        lines.drain(at);
        self.replace(lines);
        Some(decision)
    }

    /// Says that the step `number`, from 1, is done, or is not.
    pub fn set_step(&mut self, number: usize, done: bool) -> Result<(), NoSuchStep> {
        let last = self.read.step_lines.len();
        if last == 0 {
            return Err(NoSuchStep::None);
        }
        let step = number
            .checked_sub(1)
            .and_then(|at| Some((self.read.step_lines.get(at)?, &self.read.steps[at])));
        let Some((line, step)) = step else {
            return Err(NoSuchStep::Beyond { number, last });
        };
        if step.done == done {
            return Ok(());
        }
        let mut lines = self.split();
        let line = &mut lines[*line];
        // A step has its box before any other bracket.
        if let Some(open) = line.find('[') {
            line.replace_range(open + 1..open + 2, if done { "x" } else { " " });
        }
        self.replace(lines);
        Ok(())
    }

    /// Adds a step that is not done after the others.
    pub fn add_step(&mut self, text: &str) {
        let text = one_line(text);
        let mut lines = self.split();
        if let Some(last) = self.read.step_lines.last() {
            // The mark of the list is that of the step before.
            let mark = lines[*last].trim_start().chars().next().unwrap_or('-');
            // Its details go with it.
            let mut after = last + 1;
            while lines
                .get(after)
                .is_some_and(|line| line.starts_with([' ', '\t']) && !line.trim().is_empty())
            {
                after += 1;
            }
            insert(&mut lines, after, &[&format!("{mark} [ ] {text}")]);
        } else if let Some(heading) = self.read.steps_heading {
            let step = format!("- [ ] {text}");
            let blank = |at: usize| lines.get(at).is_none_or(|line| line.trim().is_empty());
            if lines.len() <= heading + 1 || !blank(heading + 1) {
                insert(&mut lines, heading + 1, &["", &step, ""]);
            } else if blank(heading + 2) {
                insert(&mut lines, heading + 2, &[&step]);
            } else {
                insert(&mut lines, heading + 2, &[&step, ""]);
            }
            // Nothing follows: no empty line at the end of the file.
            if lines.last().is_some_and(|line| line.trim().is_empty()) && lines.len() == heading + 4
            {
                lines.pop();
            }
        } else {
            let end = lines.len();
            let heading = format!("## {STEPS_HEADING}");
            let step = format!("- [ ] {text}");
            let after_text = lines.last().is_some_and(|line| !line.trim().is_empty());
            if after_text {
                insert(&mut lines, end, &["", &heading, "", &step]);
            } else {
                insert(&mut lines, end, &[&heading, "", &step]);
            }
        }
        self.replace(lines);
    }

    /// Says that there is something to try, after what is there already. One
    /// of the same title is written again, as it is now.
    pub fn add_try(&mut self, new: &Try) {
        let written = new.lines();
        let title = trial::in_one_line(&new.title);
        let mut known = self.read.tries.list.iter();
        let known = known.position(|one| one.title == title);
        let mut lines = self.split();
        let (at, until) = match (known, &self.read.tries.section) {
            (Some(nth), _) => {
                let lines = &self.read.tries.lines[nth];
                (lines.start, lines.end)
            }
            (None, Some(section)) => (section.end, section.end),
            (None, None) => (lines.len(), lines.len()),
        };
        // `split` has no line after the end of the last one.
        let (at, until) = (at.min(lines.len()), until.min(lines.len()));
        lines.drain(at..until);
        let mut new: Vec<&str> = Vec::new();
        let heading = trial::heading();
        if at > 0 && !lines[at - 1].trim().is_empty() {
            new.push("");
        }
        if self.read.tries.section.is_none() {
            new.extend([heading.as_str(), ""]);
        }
        new.extend(written.iter().map(String::as_str));
        if at < lines.len() {
            new.push("");
        }
        insert(&mut lines, at, &new);
        self.replace(lines);
    }

    /// Takes out something to try, by its number from 1, once it works. The
    /// heading goes with the last one. Returns it, or nothing when there is
    /// none of that number.
    pub fn remove_try(&mut self, number: usize) -> Option<Try> {
        let nth = number.checked_sub(1)?;
        let tries = &self.read.tries;
        let gone = tries.list.get(nth)?.clone();
        let at = match self.lines_to_try().as_slice() {
            [all] if tries.list.len() == 1 => all.clone(),
            _ => tries.lines[nth].clone(),
        };
        let mut lines = self.split();
        lines.drain(at.start..at.end.min(lines.len()));
        // No empty line is left at the end of the file.
        while at.start == lines.len() && lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        self.replace(lines);
        Some(gone)
    }

    /// The first field of this name, which is the one that counts.
    fn field(&self, name: Name) -> Option<&Field> {
        self.read.fields.iter().find(|field| field.name == name)
    }

    fn set_field(&mut self, name: Name, value: &str) {
        let mut lines = self.split();
        match self.field(name).map(|field| field.lines.start) {
            Some(at) => {
                let line = &lines[at];
                let ending = &line[bare(line).len()..];
                // What is before the value stays as it was written.
                let colon = line.find(':').map_or(0, |colon| colon + 1);
                let stars = line[colon..].len() - line[colon..].trim_start_matches('*').len();
                let line = format!("{} {value}{ending}", &line[..colon + stars]);
                lines[at] = line;
            }
            None => self.insert_field(&mut lines, name, value),
        }
        self.replace(lines);
    }

    /// Puts a field that is not there under the others, or under the title.
    fn insert_field(&self, lines: &mut Vec<String>, name: Name, value: &str) {
        let field = format!("- {}: {value}", name.word());
        if let Some(last) = self.read.fields.last() {
            insert(lines, last.lines.end, &[&field]);
            return;
        }
        let Some(title) = self.read.title_line else {
            insert(lines, 0, &[&field, ""]);
            return;
        };
        let blank = |at: usize| lines.get(at).is_none_or(|line| line.trim().is_empty());
        let (one, two) = (blank(title + 1), blank(title + 2));
        match (lines.len() - (title + 1), one, two) {
            // The title is all there is.
            (0, ..) => insert(lines, title + 1, &["", &field]),
            (_, true, true) => insert(lines, title + 2, &[&field]),
            (_, true, false) => insert(lines, title + 2, &[&field, ""]),
            (_, false, _) => insert(lines, title + 1, &["", &field, ""]),
        }
    }

    /// The lines of the text, each with what ends it.
    fn split(&self) -> Vec<String> {
        self.text.split_inclusive('\n').map(str::to_owned).collect()
    }

    fn replace(&mut self, lines: Vec<String>) {
        *self = Self::read(lines.concat());
    }
}

/// Puts new lines before the line `at`, ended as the others are.
fn insert(lines: &mut Vec<String>, at: usize, new: &[&str]) {
    let ending = match lines.first() {
        Some(first) if first.ends_with("\r\n") => "\r\n",
        _ => "\n",
    };
    // The last line of a file can have no end.
    if at == lines.len()
        && let Some(last) = lines.last_mut()
        && !last.ends_with('\n')
    {
        last.push_str(ending);
    }
    let new = new.iter().map(|line| format!("{line}{ending}"));
    lines.splice(at..at, new);
}

/// A line without what ends it.
fn bare(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

/// Several lines, or words set wide apart, as one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn yes_or_no(yes: bool) -> &'static str {
    if yes { "yes" } else { "no" }
}

fn read(text: &str) -> Read {
    let mut read = Read::default();
    let lines: Vec<&str> = text
        .strip_prefix(BYTE_ORDER_MARK)
        .unwrap_or(text)
        .split('\n')
        .map(bare)
        .collect();
    let mut at = first_written(&lines, 0);
    match lines.get(at).and_then(|line| title(line)) {
        Some(title) => {
            read.title = title.to_owned();
            read.title_line = Some(at);
            at = first_written(&lines, at + 1);
        }
        None => read.problem(
            (at < lines.len()).then_some(at),
            "the file starts with the title of the topic, as `# Title`",
        ),
    }
    let body = read_fields(&mut read, &lines, at);
    make_out_fields(&mut read, &lines);
    read_body(&mut read, &lines, body);
    if read.goal.is_empty() {
        read.problem(
            None,
            "it does not say what it is for: a few sentences are expected under its first lines",
        );
    }
    let left = read.steps.iter().filter(|step| !step.done).count();
    if read.stage == Some(Stage::Shipped) && left > 0 {
        let what = match left {
            1 => "one of its steps is not done: do it, or give it a topic of its own".to_owned(),
            _ => format!(
                "{left} of its steps are not done: do them, or give them a topic of their own"
            ),
        };
        read.problem(None, format!("it is shipped, and {what}"));
    }
    if let Some(stage) = read.stage.filter(|stage| stage.is_finished())
        && !read.decisions.is_empty()
    {
        let at = read.fields.iter().find(|field| field.name == Name::Decide);
        let at = at.map(|field| field.lines.start);
        read.problem(
            at,
            format!("it is {stage}, and waits for a decision: take it out, or take it"),
        );
    }
    for (at, line) in lines.iter().enumerate() {
        if line.starts_with("<<<<<<< ") {
            read.problem(Some(at), "a conflict of git is left here");
        }
        if let Some(private) = private(line) {
            read.problem(
                Some(at),
                format!("{private} is private, and this file is as public as the project"),
            );
        }
    }
    // Those of the whole file come last.
    read.problems
        .sort_by_key(|problem| problem.line.unwrap_or(usize::MAX));
    read
}

impl Read {
    /// `at` is counted from 0, as everywhere but in what is said.
    fn problem(&mut self, at: Option<usize>, what: impl Into<String>) {
        self.problems.push(Problem {
            line: at.map(|at| at + 1),
            what: what.into(),
        });
    }
}

/// The first line from `at` on that is not empty.
fn first_written(lines: &[&str], at: usize) -> usize {
    lines[at.min(lines.len())..]
        .iter()
        .position(|line| !line.trim().is_empty())
        .map_or(lines.len(), |found| at + found)
}

/// The title a line gives, if it is one: `# Title`.
fn title(line: &str) -> Option<&str> {
    let title = unclosed(line.strip_prefix("# ")?);
    (!title.is_empty()).then_some(title)
}

/// The words of a heading. Markdown allows it to be closed, as in
/// `# Title #`; the one of `C#` is part of its name.
fn unclosed(words: &str) -> &str {
    let words = words.trim();
    let open = words.trim_end_matches('#');
    if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim_end()
    } else {
        words
    }
}

/// Reads the lines `- Name: value` from `at` on. Returns where the rest of
/// the file starts.
fn read_fields(read: &mut Read, lines: &[&str], mut at: usize) -> usize {
    while let Some(line) = lines.get(at) {
        if let Some((name, value)) = field(line) {
            read.fields.push(Field {
                name,
                value,
                lines: at..at + 1,
            });
        } else if let Some(last) = read.fields.last_mut()
            && line.starts_with([' ', '\t'])
            && !line.trim().is_empty()
        {
            // A long value goes on under its name. Under one that is a single
            // word, it is a remark, which is kept.
            if last.name.is_list() {
                last.value.push(' ');
                last.value.push_str(line.trim());
            }
            last.lines.end = at + 1;
        } else {
            break;
        }
        at += 1;
    }
    at
}

/// The name and the value a line gives, if it is written as one. Without the
/// dash of a list, only our names are: `Note: ...` starts a sentence.
fn field(line: &str) -> Option<(Name, String)> {
    let item = ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark));
    let (name, value) = item.unwrap_or(line).split_once(':')?;
    let name = name.trim().trim_matches('*').trim();
    let known = Name::of(name);
    if known == Name::Other {
        // A step or a link can have a colon, and is not a name.
        let named = !name.is_empty() && !name.contains(['[', ']', '`', '(', '/']);
        if item.is_none() || !named {
            return None;
        }
    }
    Some((known, value.trim_start_matches('*').trim().to_owned()))
}

/// Makes out the fields we know, and says what is wrong with them.
fn make_out_fields(read: &mut Read, lines: &[&str]) {
    let fields = std::mem::take(&mut read.fields);
    let mut seen: Vec<Name> = Vec::new();
    for field in &fields {
        let at = Some(field.lines.start);
        let name = field.name;
        if !name.is_repeated() {
            if seen.contains(&name) {
                read.problem(
                    at,
                    format!("{} is there twice, and the first one counts", name.word()),
                );
                continue;
            }
            seen.push(name);
        }
        match name {
            Name::Kind => match field.value.parse() {
                Ok(kind) => read.kind = Some(kind),
                Err(error) => read.problem(at, error.to_string()),
            },
            Name::Stage => match field.value.parse() {
                Ok(stage) => read.stage = Some(stage),
                Err(error) => read.problem(at, error.to_string()),
            },
            Name::Lasting => {
                if is(&field.value, "yes") {
                    read.lasting = Some(true);
                } else if is(&field.value, "no") {
                    read.lasting = Some(false);
                } else {
                    read.problem(
                        at,
                        format!("Meant to last is yes or no, not {:?}", field.value),
                    );
                }
            }
            Name::Theme => match field.value.as_str() {
                "" => read.problem(at, "Theme is there without a theme"),
                theme => read.theme = Some(theme.to_owned()),
            },
            Name::Needs => add_names(&mut read.needs, &field.value),
            Name::Branch => add_names(&mut read.branches, &field.value),
            Name::Decide => {
                let more = &lines[field.lines.start + 1..field.lines.end];
                let (decision, wrong) = Decision::read(&field.value, more);
                if let Some(wrong) = wrong {
                    read.problem(at, wrong);
                }
                read.decisions.push(decision);
            }
            Name::Other => {}
        }
    }
    if !seen.contains(&Name::Stage) {
        read.problem(
            None,
            "it has no stage: a line `- Stage: idea`, or another one, is expected right under \
             its title",
        );
    }
    read.fields = fields;
}

/// Adds the names a value lists, each once. No name has a space in it, nor
/// one of the marks that are put around or between them.
fn add_names(names: &mut Vec<String>, value: &str) {
    let written = value.split([',', ' ', '\t']);
    let written = written.map(|name| name.trim_matches(['`', ';']));
    for name in written.filter(|name| !name.is_empty()) {
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
}

/// Reads what is under the fields: what the topic is for, and its steps.
fn read_body(read: &mut Read, lines: &[&str], from: usize) {
    let mut goal: Option<Vec<&str>> = Some(Vec::new());
    // What a block of code was opened with: nothing in it is a step.
    let mut code: Option<&str> = None;
    let mut headings = Vec::new();
    for (at, line) in lines.iter().enumerate().skip(from) {
        if let Some(fence) = fence(line) {
            match code {
                Some(open) if fence.starts_with(open) && line.trim() == fence => code = None,
                Some(_) => {}
                None => code = Some(fence),
            }
        } else if code.is_none() {
            if let Some(heading) = heading(line) {
                let depth = line.len() - line.trim_start_matches('#').len();
                headings.push((at, depth, heading));
                if read.steps_heading.is_none() && heading.eq_ignore_ascii_case(STEPS_HEADING) {
                    read.steps_heading = Some(at);
                }
                close(&mut goal, read);
            }
            match step(line) {
                Some(Ok(step)) => {
                    close(&mut goal, read);
                    if step.text.is_empty() {
                        read.problem(Some(at), "this step does not say what it is");
                    }
                    read.steps.push(step);
                    read.step_lines.push(at);
                }
                Some(Err(())) => read.problem(
                    Some(at),
                    "this looks like a step, and is not one: a step is `- [ ] what` or, once \
                     done, `- [x] what`",
                ),
                None => {}
            }
        }
        if let Some(goal) = &mut goal {
            goal.push(line);
        }
    }
    close(&mut goal, read);
    read.tries = trial::read(lines, &headings);
    for nth in 0..read.tries.list.len() {
        if let Some(what) = read.tries.list[nth].lacks() {
            read.problem(Some(read.tries.lines[nth].start), what);
        }
    }
}

/// What the topic is for ends here, if it had not before.
fn close(goal: &mut Option<Vec<&str>>, read: &mut Read) {
    if let Some(lines) = goal.take() {
        read.goal = lines.join("\n").trim().to_owned();
    }
}

/// The marks that open or close a block of code.
fn fence(line: &str) -> Option<&str> {
    let line = line.trim_start();
    ['`', '~'].into_iter().find_map(|mark| {
        let marks = line.len() - line.trim_start_matches(mark).len();
        (marks >= 3).then(|| &line[..marks])
    })
}

fn heading(line: &str) -> Option<&str> {
    let words = line.trim_start_matches('#');
    let marks = line.len() - words.len();
    ((1..=6).contains(&marks) && words.starts_with([' ', '\t']))
        .then(|| unclosed(words).trim_end_matches(':').trim_end())
}

/// The step a line is, if it is one. The error is a line that was surely
/// meant as one.
fn step(line: &str) -> Option<Result<Step, ()>> {
    // What is indented more is a detail of the step before.
    let line = line.strip_prefix(' ').unwrap_or(line);
    let item = line.strip_prefix(['-', '*', '+'])?;
    let (inside, after) = item.trim_start().strip_prefix('[')?.split_once(']')?;
    if !matches!(inside.trim(), "" | "x" | "X") {
        return None;
    }
    // `[x](address)` is a link.
    if after.starts_with(['(', '[', ':']) {
        return None;
    }
    let spaced =
        item.starts_with([' ', '\t']) && (after.is_empty() || after.starts_with([' ', '\t']));
    Some(if spaced && inside.len() == 1 {
        Ok(Step {
            done: inside != " ",
            text: after.trim().to_owned(),
        })
    } else {
        Err(())
    })
}

/// What a line has that is about a person or their computer, among what can
/// be recognised: the path of a home directory, and a mail address.
fn private(line: &str) -> Option<String> {
    for home in ["/home/", "/Users/", "\\Users\\"] {
        for (at, _) in line.match_indices(home) {
            let user: String = line[at + home.len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || "._-".contains(*c))
                .collect();
            // In the middle of an address of the web, it is a page.
            let page = home.starts_with('/') && line[..at].ends_with(char::is_alphanumeric);
            if !user.is_empty() && !page {
                return Some(format!("the path {home}{user}"));
            }
        }
    }
    line.split(|c: char| c.is_whitespace() || "<>()[]`\"',;:".contains(c))
        .find(|word| is_mail_address(word))
        .map(|address| format!("the address {address}"))
}

fn is_mail_address(word: &str) -> bool {
    let Some((name, host)) = word.trim_end_matches('.').split_once('@') else {
        return false;
    };
    let plain = |c: char| c.is_alphanumeric() || ".-_+".contains(c);
    // `git@host` is how a repository is reached, and nobody.
    !name.is_empty()
        && name != "git"
        && name.chars().all(plain)
        && host.chars().all(plain)
        && host.rsplit_once('.').is_some_and(|(site, end)| {
            !site.is_empty() && end.chars().filter(|c| c.is_alphabetic()).count() >= 2
        })
}

#[cfg(test)]
mod tests;
