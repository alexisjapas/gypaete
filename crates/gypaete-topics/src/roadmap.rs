//! Where the topics of a project stand together: what each one needs, what is
//! missing before it can be done and what it opens the way to.
//!
//! What a topic is comes from its file: that of main, and that of a branch
//! that changed it. What is live, whether an agent is at work on it, is told
//! by whoever knows, and nothing here asks for it. The words of files can be
//! wrong: a need that names no topic, or that comes back to where it started,
//! is passed over here, and [`problems`] says it.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::folder::Entry;
use crate::text::{Problem, Topic};
use crate::words::Stage;

/// One topic, as main has it and as the branches that work on it do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    /// `None` when it is not in main yet.
    pub main: Option<Topic>,
    /// What branches made of it, by the name of each. The first one is the
    /// one that is shown.
    pub branches: Vec<(String, Topic)>,
}

impl Known {
    /// A topic that only main has.
    #[must_use]
    pub fn in_main(name: impl Into<String>, topic: Topic) -> Self {
        Self {
            name: name.into(),
            main: Some(topic),
            branches: Vec::new(),
        }
    }

    /// Whether a branch works on it: it has its name, or is named in main or
    /// in what the branch itself made of the file.
    #[must_use]
    pub fn is_worked_on_by(&self, branch: &str) -> bool {
        let own = self.branches.iter().filter(|(name, _)| name == branch);
        let versions = self.main.iter().chain(own.map(|(_, topic)| topic));
        is_tied(&self.name, branch, versions)
    }

    /// Whether main says that it is there: being tried, or shipped.
    fn is_met(&self) -> bool {
        let stage = self.main.as_ref().and_then(Topic::stage);
        stage.is_some_and(Stage::is_met)
    }
}

/// Puts the versions of each topic together, from the name of the topic, the
/// branch, which is empty for main, and the text of each file.
#[must_use]
pub fn gather<'a>(files: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>) -> Vec<Known> {
    let mut known: BTreeMap<&str, Known> = BTreeMap::new();
    for (name, branch, text) in files {
        let topic = Topic::read(text);
        let known = known.entry(name).or_insert_with(|| Known {
            name: name.to_owned(),
            main: None,
            branches: Vec::new(),
        });
        if branch.is_empty() {
            known.main = Some(topic);
        } else {
            known.branches.push((branch.to_owned(), topic));
        }
    }
    known.into_values().collect()
}

/// Whether `branch` works on the topic `name`, by its name or by what is
/// written in these versions of its file.
#[must_use]
pub fn is_tied<'a>(
    name: &str,
    branch: &str,
    versions: impl IntoIterator<Item = &'a Topic>,
) -> bool {
    let mut named = versions.into_iter().flat_map(Topic::branches);
    name == branch.replace('/', "-") || named.any(|named| named == branch)
}

/// The topic that a worktree is for, among those of its project: the one its
/// `branch` works on, or else the one an agent was last started on there,
/// `started_on`. What the files say comes first: an agent writes there what it
/// went on to. This is the only place that says it, for the window, the daemon
/// and auto-mode not to disagree on who is on a topic.
#[must_use]
pub fn topic_of_worktree<'a>(
    known: &'a [Known],
    branch: &str,
    started_on: &str,
) -> Option<&'a Known> {
    let mut all = known.iter();
    let tied = all.find(|topic| !branch.is_empty() && topic.is_worked_on_by(branch));
    tied.or_else(|| known.iter().find(|topic| topic.name == started_on))
}

/// What is known of the agents of a topic, which is not in its file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Live {
    /// None is at work on it.
    #[default]
    Nobody,
    Working,
    /// One cannot go on without the user.
    Waiting,
}

/// Where a topic is, in the one word that matters the most now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// An agent works on it.
    Working,
    /// An agent on it waits for the user.
    Waiting,
    /// Nothing is missing, and nobody works on it.
    Ready,
    /// So many topics are to be done before it.
    Missing(usize),
    /// In the project, and being tried.
    Trial,
    Shipped,
    Paused,
    Dropped,
}

/// Where one topic stands among the others, which are given by their place
/// in [`Roadmap::topics`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub name: String,
    /// What is shown of it: what the branch in `from` made of it, or main.
    pub topic: Topic,
    /// The branch it is read from; `None` for main.
    pub from: Option<String>,
    /// Main does not have it yet.
    pub only_on_a_branch: bool,
    /// Where it is today; `None` when its file does not say it in a word
    /// that is known. A branch that says `trial` is in development until it
    /// is merged.
    pub stage: Option<Stage>,
    /// What its stage is once that branch is merged, when it is another.
    pub once_merged: Option<Stage>,
    /// What needs it does not wait for it: main has it, being tried or
    /// shipped.
    pub is_met: bool,
    pub state: State,
    /// What it needs, as it is written. One that is not there is in
    /// `without_a_file`.
    pub needs: Vec<usize>,
    /// The needs that have no file, by the names given. The file of a topic
    /// that is finished is deleted with its milestone: they are taken as
    /// done, and are not missing.
    pub without_a_file: Vec<String>,
    /// All that is to be done before it, in the order to do it in.
    pub missing: Vec<usize>,
    /// Those that need it and are not done.
    pub opens: Vec<usize>,
}

impl Standing {
    /// Its title, or its name when it has none.
    #[must_use]
    pub fn title(&self) -> &str {
        match self.topic.title() {
            "" => &self.name,
            title => title,
        }
    }

    /// Nothing is left to do on it.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        matches!(self.state, State::Shipped | State::Dropped)
    }
}

/// The topics of a project, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roadmap {
    pub topics: Vec<Standing>,
}

impl Roadmap {
    /// `live` tells of the topics that agents are on, by name.
    #[must_use]
    pub fn new(known: &[Known], live: &HashMap<String, Live>) -> Self {
        let is_there = |known: &&Known| known.main.is_some() || !known.branches.is_empty();
        let mut known: Vec<&Known> = known.iter().filter(is_there).collect();
        known.sort_by(|a, b| a.name.cmp(&b.name));
        known.dedup_by(|a, b| a.name == b.name);
        let at: HashMap<&str, usize> = known
            .iter()
            .enumerate()
            .map(|(at, known)| (known.name.as_str(), at))
            .collect();
        let mut topics: Vec<Standing> = known
            .iter()
            .filter_map(|known| standing(known, &at))
            .collect();
        let met: Vec<bool> = topics.iter().map(|topic| topic.is_met).collect();
        let needs: Vec<Vec<usize>> = topics.iter().map(|topic| topic.needs.clone()).collect();
        for (at, topic) in topics.iter_mut().enumerate() {
            if !met[at] {
                topic.missing = missing_before(at, &needs, &met);
            }
            topic.opens = (0..needs.len())
                .filter(|other| *other != at && !met[*other] && needs[*other].contains(&at))
                .collect();
            let live = live.get(&topic.name).copied().unwrap_or_default();
            topic.state = state(topic, live);
        }
        Self { topics }
    }

    /// The place of a topic, by its name.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<usize> {
        self.topics
            .binary_search_by(|topic| topic.name.as_str().cmp(name))
            .ok()
    }

    /// Those that a picture of the work shows: all that is not finished, and
    /// what is finished and that one of those needs. The others are counted.
    #[must_use]
    pub fn open(&self) -> Vec<usize> {
        let mut shown: HashSet<usize> = HashSet::new();
        for (at, topic) in self.topics.iter().enumerate() {
            if !topic.is_finished() {
                shown.insert(at);
                shown.extend(&topic.needs);
            }
        }
        let mut shown: Vec<usize> = shown.into_iter().collect();
        shown.sort_unstable();
        shown
    }
}

/// Where a topic stands by itself. What depends on the others is still to be
/// found.
fn standing(known: &Known, at: &HashMap<&str, usize>) -> Option<Standing> {
    let main = known.main.as_ref();
    let (from, topic) = match known.branches.first() {
        Some((branch, topic)) => (Some(branch.clone()), topic),
        None => (None, main?),
    };
    let in_main = main.and_then(Topic::stage);
    let mut stage = topic.stage();
    let mut once_merged = None;
    if from.is_some() {
        if stage != in_main && stage.is_some_and(|stage| stage.is_met()) {
            once_merged = stage;
            stage = Some(match in_main {
                Some(stage) if stage.is_met() => stage,
                _ => Stage::Development,
            });
        } else if known.is_met() && stage.is_some_and(|stage| stage < Stage::Trial) {
            // What main has is still there while more is made of it.
            stage = in_main;
        }
    }
    let mut needs = Vec::new();
    let mut without_a_file = Vec::new();
    for need in topic.needs() {
        match at.get(need.as_str()) {
            Some(_) if *need == known.name => {}
            Some(at) => needs.push(*at),
            None => without_a_file.push(need.clone()),
        }
    }
    Some(Standing {
        name: known.name.clone(),
        topic: topic.clone(),
        from,
        only_on_a_branch: main.is_none(),
        stage,
        once_merged,
        is_met: known.is_met(),
        state: State::Ready,
        needs,
        without_a_file,
        missing: Vec::new(),
        opens: Vec::new(),
    })
}

fn state(topic: &Standing, live: Live) -> State {
    match (live, topic.stage) {
        (Live::Waiting, _) => State::Waiting,
        (Live::Working, _) => State::Working,
        (Live::Nobody, Some(Stage::Paused)) => State::Paused,
        (Live::Nobody, Some(Stage::Dropped)) => State::Dropped,
        (Live::Nobody, Some(Stage::Shipped)) => State::Shipped,
        (Live::Nobody, Some(Stage::Trial)) => State::Trial,
        (Live::Nobody, _) => match topic.missing.len() {
            0 => State::Ready,
            missing => State::Missing(missing),
        },
    }
}

/// All that is to be done before the topic `of`: what each needs comes before
/// it. Needs that come back to where they started are followed once.
fn missing_before(of: usize, needs: &[Vec<usize>], met: &[bool]) -> Vec<usize> {
    let mut order = Vec::new();
    let mut seen = HashSet::from([of]);
    // Each with how many of its needs were followed. Not by calls: a chain
    // is as long as the files make it.
    let mut path = vec![(of, 0)];
    while let Some((at, followed)) = path.last_mut() {
        let Some(need) = needs[*at].get(*followed).copied() else {
            if *at != of {
                order.push(*at);
            }
            path.pop();
            continue;
        };
        *followed += 1;
        if !met[need] && seen.insert(need) {
            path.push((need, 0));
        }
    }
    order
}

/// What is to be corrected in what the topics of a folder need, each with the
/// name of the topic whose file it is in.
#[must_use]
pub fn problems(entries: &[Entry]) -> Vec<(String, Problem)> {
    let readable = |entry: &'_ Entry| entry.topic.is_ok();
    let at: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| (entry.name.as_str(), at))
        .collect();
    let mut found = Vec::new();
    let mut needs: Vec<Vec<usize>> = Vec::new();
    for entry in entries {
        let mut theirs = Vec::new();
        for need in entry.topic.as_ref().map_or(&[][..], Topic::needs) {
            let what = match at.get(need.as_str()) {
                _ if *need == entry.name => Some("it needs itself".to_owned()),
                None => Some(format!(
                    "it needs {need}, which has no file here. If it is finished and its file \
                     was deleted, take it out of this line; if not, correct its name. Until \
                     then it is taken as done"
                )),
                Some(at) => {
                    theirs.push(*at);
                    let stage = entries[*at].topic.as_ref().ok().and_then(Topic::stage);
                    (stage == Some(Stage::Dropped))
                        .then(|| format!("it needs {need}, which is dropped: it will not come"))
                }
            };
            found.extend(what.map(|what| (entry, what)));
        }
        needs.push(theirs);
    }
    for round in rounds(&needs) {
        let entry = &entries[round[0]];
        if readable(entry) {
            let names: Vec<&str> = round[1..]
                .iter()
                .chain(&round[..1])
                .map(|at| entries[*at].name.as_str())
                .collect();
            let what = format!(
                "it needs {}: they wait for each other, and none can be first",
                names.join(", which needs ")
            );
            found.push((entry, what));
        }
    }
    let line = |entry: &Entry| entry.topic.as_ref().ok().and_then(Topic::needs_line);
    let found = found.into_iter().map(|(entry, what)| {
        let line = line(entry);
        (entry.name.clone(), Problem { line, what })
    });
    let mut found: Vec<(String, Problem)> = found.collect();
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    found
}

/// The needs that come back to where they started, one way round for each
/// group of topics that wait for each other, from its first one.
fn rounds(needs: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut rounds = Vec::new();
    let mut told: HashSet<usize> = HashSet::new();
    for start in 0..needs.len() {
        if told.contains(&start) {
            continue;
        }
        // The shortest way back, looked for from near to far.
        let mut before: HashMap<usize, usize> = HashMap::new();
        let mut next = std::collections::VecDeque::from([start]);
        while let Some(at) = next.pop_front() {
            if needs[at].contains(&start) {
                let mut round = vec![at];
                while let Some(at) = round.last().and_then(|at| before.get(at)) {
                    round.push(*at);
                }
                round.reverse();
                told.extend(&round);
                rounds.push(round);
                break;
            }
            for need in &needs[at] {
                if *need != start && !before.contains_key(need) {
                    before.insert(*need, at);
                    next.push_back(*need);
                }
            }
        }
    }
    rounds
}

#[cfg(test)]
mod tests;
