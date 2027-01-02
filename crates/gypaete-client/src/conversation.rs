//! The conversation of a session whose agent runs without its terminal
//! (ADR 0072), as a client knows it, and what it is shown as.

use std::fmt;
use std::sync::{Arc, Weak};

use gypaete_proto::{
    AgentChoice, AskedStep, ClientRequest, ConversationAbilities, ConversationReply,
    ConversationRequest, ConversationState, ConversationUpdate, Entry, EntryKind, RequestAnswer,
    Say, ServerReply, SessionId, Step, StepKind, StepState,
};

use crate::terminal::Shared;
use crate::{ClientError, Inner, unexpected};

/// What a client was told of a conversation so far.
#[derive(Clone, Debug, Default)]
pub struct Conversation {
    run: u64,
    seen: u64,
    /// By their identifiers, which go up. Shared with who shows them, who
    /// can have them all again at each change for next to nothing.
    entries: Vec<Arc<Entry>>,
    older: bool,
    state: ConversationState,
    abilities: ConversationAbilities,
}

/// A piece of a conversation as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// What was said, by either, or what happened: any entry but a step.
    Entry(Arc<Entry>),
    /// Steps that follow one another, which make one line.
    Steps(Steps),
}

/// Steps that follow one another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Steps(pub Vec<OneStep>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OneStep {
    /// A step, always.
    pub entry: Arc<Entry>,
    /// How many steps the agent that this one started took.
    pub inside: usize,
}

impl OneStep {
    pub fn step(&self) -> Option<&Step> {
        match &self.entry.what {
            EntryKind::Step(step) => Some(step),
            _ => None,
        }
    }
}

impl Conversation {
    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.entries
    }

    /// Whether there are entries before the first of [`Self::entries`], for
    /// [`Talker::read_older`].
    pub fn has_older(&self) -> bool {
        self.older
    }

    pub fn state(&self) -> &ConversationState {
        &self.state
    }

    pub fn abilities(&self) -> &ConversationAbilities {
        &self.abilities
    }

    /// Whether anything was heard of it yet.
    pub fn is_known(&self) -> bool {
        self.run != 0
    }

    pub(crate) fn next(&self) -> ConversationRequest {
        ConversationRequest::Next {
            run: self.run,
            seen: self.seen,
        }
    }

    /// Takes in what is new.
    pub(crate) fn apply(&mut self, update: ConversationUpdate) {
        let ConversationUpdate {
            run,
            number,
            whole,
            older,
            entries,
            added,
            removed,
            state,
            abilities,
        } = update;
        if whole {
            self.entries.clear();
            self.older = older;
        }
        for entry in entries {
            self.put(entry);
        }
        let mut is_missing = false;
        for added in added {
            let known = self
                .entries
                .binary_search_by_key(&added.entry, |entry| entry.id)
                .ok()
                .map(|index| &mut Arc::make_mut(&mut self.entries[index]).what);
            match known {
                Some(EntryKind::Words { text, .. }) if text.len() as u64 == added.at => {
                    text.push_str(&added.text);
                }
                _ => is_missing = true,
            }
        }
        self.entries.retain(|entry| !removed.contains(&entry.id));
        if let Some(state) = state {
            self.state = state;
        }
        if let Some(abilities) = abilities {
            self.abilities = abilities;
        }
        self.run = run;
        // It does not happen. If it did, everything would be asked again
        // rather than shown with a hole.
        self.seen = if is_missing { 0 } else { number };
    }

    /// Takes in entries from before those that are known.
    fn add_older(&mut self, update: ConversationUpdate) {
        if update.run != self.run {
            return;
        }
        for entry in update.entries {
            self.put(entry);
        }
        self.older = update.older;
    }

    fn put(&mut self, entry: Entry) {
        let entry = Arc::new(entry);
        match self
            .entries
            .binary_search_by_key(&entry.id, |known| known.id)
        {
            Ok(index) => self.entries[index] = entry,
            Err(index) => self.entries.insert(index, entry),
        }
    }

    /// What is shown, in order. What an agent does that was started by
    /// another is in the step that started it, and only counted here.
    pub fn blocks(&self) -> Vec<Block> {
        let mut blocks: Vec<Block> = Vec::new();
        // What it waits to be allowed is told by what it asks.
        let asked = |id: u64| {
            let mut requests = self.state.requests.iter();
            requests.any(|request| request.entry == id)
        };
        for entry in self.entries.iter().filter(|entry| !asked(entry.id)) {
            let is_step = matches!(entry.what, EntryKind::Step(_));
            if entry.within != 0 {
                let parent = blocks.iter_mut().rev().find_map(|block| match block {
                    Block::Steps(Steps(steps)) => {
                        steps.iter_mut().find(|step| step.entry.id == entry.within)
                    }
                    Block::Entry(_) => None,
                });
                if let Some(parent) = parent.filter(|_| is_step) {
                    parent.inside += 1;
                }
                continue;
            }
            if !is_step {
                // What a later version has, and this one cannot show.
                if entry.what != EntryKind::Unknown {
                    blocks.push(Block::Entry(Arc::clone(entry)));
                }
                continue;
            }
            let one = OneStep {
                entry: Arc::clone(entry),
                inside: 0,
            };
            match blocks.last_mut() {
                Some(Block::Steps(Steps(steps))) => steps.push(one),
                _ => blocks.push(Block::Steps(Steps(vec![one]))),
            }
        }
        blocks
    }
}

impl Block {
    /// What it is known by, from one time to the next: the first of its
    /// entries.
    pub fn id(&self) -> u64 {
        match self {
            Block::Entry(entry) => entry.id,
            Block::Steps(Steps(steps)) => steps.first().map_or(0, |step| step.entry.id),
        }
    }
}

/// Which rows are not as they were, and how many take their place.
pub fn replaced<T: PartialEq>(
    before: &[T],
    after: &[T],
) -> Option<(std::ops::Range<usize>, usize)> {
    let same = before
        .iter()
        .zip(after)
        .take_while(|(one, other)| one == other);
    let start = same.count();
    if start == before.len() && start == after.len() {
        return None;
    }
    let left = before.len().min(after.len()) - start;
    let same = before.iter().rev().zip(after.iter().rev()).take(left);
    let end = same.take_while(|(one, other)| one == other).count();
    Some((start..before.len() - end, after.len() - end - start))
}

impl Steps {
    fn steps(&self) -> impl Iterator<Item = &Step> {
        self.0.iter().filter_map(OneStep::step)
    }

    /// Those that do not go on any more.
    fn over(&self) -> impl Iterator<Item = &Step> {
        self.steps().filter(|step| step.state != StepState::Running)
    }

    /// Whether one of them goes on.
    pub fn is_under_way(&self) -> bool {
        self.steps().any(|step| step.state == StepState::Running)
    }

    /// How many did not go as the agent wanted.
    pub fn failed(&self) -> usize {
        let failed = |step: &&Step| step.state == StepState::Failed;
        self.steps().filter(failed).count()
    }

    /// How long they took, from the first to the last that ended, in
    /// milliseconds.
    pub fn took_ms(&self) -> Option<u64> {
        let began = self.0.first()?.entry.unix_ms;
        let ended = self.steps().map(|step| step.ended_unix_ms).max()?;
        ended.checked_sub(began)
    }

    /// What was done, in a few words: "Searched once, read 3 files". Empty
    /// while the first of them goes on.
    pub fn in_words(&self) -> String {
        // Each kind once, where it first comes.
        let mut kinds: Vec<StepKind> = Vec::new();
        for step in self.over() {
            if !kinds.contains(&step.kind) {
                kinds.push(step.kind);
            }
        }
        let parts: Vec<String> = kinds.iter().map(|kind| self.of_kind(*kind)).collect();
        let words = parts.join(", ");
        let mut characters = words.chars();
        match characters.next() {
            Some(first) => first.to_uppercase().chain(characters).collect(),
            None => words,
        }
    }

    fn of_kind(&self, kind: StepKind) -> String {
        let of_kind = || self.over().filter(|step| step.kind == kind);
        let count = of_kind().count();
        // A file that is read or changed twice is one file.
        let files = || {
            let mut files: Vec<&str> = of_kind().map(|step| step.what.as_str()).collect();
            files.sort_unstable();
            files.dedup();
            files.len()
        };
        let many = |one: &str, several: &str, count: usize| match count {
            1 => one.to_owned(),
            count => several.replace("{}", &count.to_string()),
        };
        match kind {
            StepKind::Read => many("read 1 file", "read {} files", files()),
            StepKind::Search => many("searched once", "searched {} times", count),
            StepKind::Change => many("edited 1 file", "edited {} files", files()),
            StepKind::Command => many("ran 1 command", "ran {} commands", count),
            StepKind::Web => many("looked at the web", "looked at the web {} times", count),
            StepKind::Agent => many("started 1 agent", "started {} agents", count),
            StepKind::Ask => many("asked you once", "asked you {} times", count),
            StepKind::Other => many("1 other step", "{} other steps", count),
        }
    }
}

/// Speaks to the agent of a session one is attached to. Each method waits
/// for the daemon, so it can be taken to another thread.
#[derive(Clone)]
pub struct Talker {
    client: Arc<Inner>,
    session: SessionId,
    shared: Weak<Shared>,
}

impl fmt::Debug for Talker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Talker")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl Talker {
    pub(crate) fn new(client: &Arc<Inner>, session: &SessionId, shared: &Arc<Shared>) -> Self {
        Self {
            client: Arc::clone(client),
            session: session.clone(),
            shared: Arc::downgrade(shared),
        }
    }

    /// Says something to the agent, which reads it at once, or after the step
    /// it is at. [`Say::key`] is to be like no other.
    pub fn say(&self, say: Say) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::Say(say))
    }

    /// Takes back what was said and is not read yet.
    pub fn take_back(&self, key: &str) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::TakeBack(key.to_owned()))
    }

    /// Stops what the agent does.
    pub fn interrupt(&self) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::Interrupt)
    }

    pub fn answer(&self, id: &str, answer: RequestAnswer) -> Result<(), ClientError> {
        let id = id.to_owned();
        self.ask_for(ConversationRequest::Answer { id, answer })
    }

    /// Changes the model or the effort; what is empty stays.
    pub fn set_choice(&self, choice: AgentChoice) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::SetChoice(choice))
    }

    pub fn set_mode(&self, mode: &str) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::SetMode(mode.to_owned()))
    }

    /// Stops something that runs in the background.
    pub fn stop_task(&self, id: &str) -> Result<(), ClientError> {
        self.ask_for(ConversationRequest::StopTask(id.to_owned()))
    }

    /// All that is held of what a step gave, and whether it gave more.
    pub fn read_output(&self, entry: u64) -> Result<(String, bool), ClientError> {
        match self.request(ConversationRequest::ReadOutput { entry })? {
            ConversationReply::Output { text, cut } => Ok((text, cut)),
            other => Err(unexpected(ServerReply::Conversation(other))),
        }
    }

    /// All of the step a request is about, when it has only a part of it.
    pub fn read_asked(&self, request: &str) -> Result<AskedStep, ClientError> {
        match self.request(ConversationRequest::ReadAsked(request.to_owned()))? {
            ConversationReply::Asked(asked) => Ok(*asked),
            other => Err(unexpected(ServerReply::Conversation(other))),
        }
    }

    /// Has the conversation go further back. Its terminal says when it has.
    pub fn read_older(&self) -> Result<(), ClientError> {
        let first = self.shared.upgrade().and_then(|shared| {
            let known = shared.conversation.lock();
            known.entries.first().map(|entry| entry.id)
        });
        let Some(before) = first else {
            return Ok(());
        };
        match self.request(ConversationRequest::ReadEntries { before })? {
            ConversationReply::Update(update) => {
                if let Some(shared) = self.shared.upgrade() {
                    shared.conversation.lock().add_older(*update);
                    shared.emit(crate::RemoteEvent::Conversation);
                }
                Ok(())
            }
            other => Err(unexpected(ServerReply::Conversation(other))),
        }
    }

    fn ask_for(&self, request: ConversationRequest) -> Result<(), ClientError> {
        match self.request(request)? {
            ConversationReply::Ok => Ok(()),
            other => Err(unexpected(ServerReply::Conversation(other))),
        }
    }

    fn request(&self, request: ConversationRequest) -> Result<ConversationReply, ClientError> {
        let request = ClientRequest::Conversation {
            session: self.session.clone(),
            request,
        };
        match self.client.request(request)? {
            ServerReply::Conversation(ConversationReply::Error(error)) => {
                Err(self.client.refused(error))
            }
            ServerReply::Conversation(reply) => Ok(reply),
            other => Err(unexpected(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use gypaete_proto::{SaidByUser, TextAdded};

    use super::*;

    fn step(id: u64, within: u64, kind: StepKind, what: &str) -> Entry {
        Entry {
            id,
            unix_ms: 1000 * id,
            within,
            what: EntryKind::Step(Step {
                kind,
                what: what.to_owned(),
                state: StepState::Done,
                ended_unix_ms: 1000 * id + 500,
                ..Step::default()
            }),
        }
    }

    fn words(id: u64, text: &str) -> Entry {
        Entry {
            id,
            unix_ms: 1000 * id,
            within: 0,
            what: EntryKind::Words {
                text: text.to_owned(),
                open: true,
            },
        }
    }

    fn update(number: u64, entries: Vec<Entry>) -> ConversationUpdate {
        ConversationUpdate {
            run: 7,
            number,
            entries,
            ..ConversationUpdate::default()
        }
    }

    #[test]
    fn what_is_new_goes_where_it_belongs() {
        let mut known = Conversation::default();
        assert!(!known.is_known());
        assert_eq!(known.next(), ConversationRequest::Next { run: 0, seen: 0 });
        known.apply(ConversationUpdate {
            whole: true,
            older: true,
            ..update(3, vec![words(5, "One"), words(8, "Two")])
        });
        known.apply(ConversationUpdate {
            added: vec![TextAdded {
                entry: 8,
                at: 3,
                text: " three".to_owned(),
            }],
            removed: vec![5],
            ..update(4, vec![words(9, "Last")])
        });
        let shown = [words(8, "Two three"), words(9, "Last")].map(Arc::new);
        assert_eq!(known.entries(), shown);
        assert_eq!(known.next(), ConversationRequest::Next { run: 7, seen: 4 });
        assert!(known.has_older());
        known.add_older(update(0, vec![words(2, "First")]));
        assert!(!known.has_older());
        assert_eq!(known.entries()[0].id, 2);
        // What a host that is gone had is not mixed with it.
        known.add_older(ConversationUpdate {
            run: 6,
            ..update(0, vec![words(1, "Other")])
        });
        assert_eq!(known.entries().len(), 3);
    }

    #[test]
    fn a_hole_has_everything_asked_again() {
        let mut known = Conversation::default();
        known.apply(update(3, vec![words(5, "One")]));
        known.apply(ConversationUpdate {
            added: vec![TextAdded {
                entry: 5,
                at: 9,
                text: "?".to_owned(),
            }],
            ..update(4, Vec::new())
        });
        assert_eq!(known.next(), ConversationRequest::Next { run: 7, seen: 0 });
        assert_eq!(known.entries(), [Arc::new(words(5, "One"))]);
    }

    #[test]
    fn steps_that_follow_one_another_make_one_line() {
        let said = Entry {
            id: 1,
            unix_ms: 1000,
            within: 0,
            what: EntryKind::Said(SaidByUser::default()),
        };
        let mut known = Conversation::default();
        known.apply(update(
            1,
            vec![
                said,
                step(2, 0, StepKind::Search, "offset"),
                step(3, 0, StepKind::Read, "a.rs"),
                step(4, 0, StepKind::Read, "b.rs"),
                step(5, 0, StepKind::Read, "a.rs"),
                words(6, "Found"),
                step(7, 0, StepKind::Agent, "Look"),
                step(8, 7, StepKind::Read, "c.rs"),
                step(9, 0, StepKind::Command, "make"),
            ],
        ));
        let blocks = known.blocks();
        let ids: Vec<u64> = blocks.iter().map(Block::id).collect();
        assert_eq!(ids, [1, 2, 6, 7]);
        let Block::Steps(first) = &blocks[1] else {
            panic!("steps");
        };
        assert_eq!(first.in_words(), "Searched once, read 2 files");
        assert_eq!(first.took_ms(), Some(3500));
        assert!(!first.is_under_way());
        let Block::Steps(second) = &blocks[3] else {
            panic!("steps");
        };
        assert_eq!(second.in_words(), "Started 1 agent, ran 1 command");
        assert_eq!(second.0[0].inside, 1);
        assert_eq!(second.0.len(), 2);
    }

    #[test]
    fn what_is_not_done_yet_is_not_told_as_done() {
        let mut goes_on = step(3, 0, StepKind::Command, "make");
        if let EntryKind::Step(step) = &mut goes_on.what {
            step.state = StepState::Running;
        }
        let mut known = Conversation::default();
        let read = step(2, 0, StepKind::Read, "a.rs");
        known.apply(update(1, vec![read, goes_on]));
        let in_words = |known: &Conversation| match known.blocks().last() {
            Some(Block::Steps(steps)) => (steps.in_words(), steps.0.len()),
            _ => panic!("steps"),
        };
        assert_eq!(in_words(&known), ("Read 1 file".to_owned(), 2));
        // What it waits to be allowed is not among them.
        let request = gypaete_proto::AgentRequest {
            id: "1".to_owned(),
            within: 0,
            entry: 3,
            what: gypaete_proto::RequestKind::Unknown,
        };
        known.apply(ConversationUpdate {
            state: Some(ConversationState {
                requests: vec![request],
                ..ConversationState::default()
            }),
            ..update(2, Vec::new())
        });
        assert_eq!(in_words(&known), ("Read 1 file".to_owned(), 1));
    }
}
