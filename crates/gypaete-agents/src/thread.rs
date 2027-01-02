//! The thread of a conversation (ADR 0072): what was said and done, what is
//! so at the moment, and what of it a client does not have.
//!
//! Each change has a number. A client tells the last one it has, and is
//! given what came after it in one piece, whatever happened in between: as
//! for the screen of a terminal (ADR 0015), one that asks less often is sent
//! less. Of a text that is being written it is sent what was added.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_proto::{
    ConversationAbilities, ConversationState, ConversationUpdate, Entry, EntryKind, StepState,
    TextAdded, TurnEnd,
};

/// How many entries a client that has none is sent: what it shows first.
/// Those before are for it to ask.
const FIRST_ENTRIES: usize = 60;
/// How many are sent at once when it asks for those before.
const MORE_ENTRIES: usize = 100;
/// How many entries are held. The oldest are forgotten first: the agent goes
/// on, and remembers what it remembers.
const MOST_ENTRIES: usize = 20_000;
/// How much of what a step gave goes with its entry, in bytes: a few lines,
/// to see what it was.
const OUTPUT_WITH_ENTRY: usize = 2 << 10;
/// How much of it is held for whoever asks.
const OUTPUT_HELD: usize = 256 << 10;
/// How much is held of all of them: those of the oldest steps go first.
const OUTPUTS_HELD: usize = 16 << 20;
/// Of how many texts it is known how long they were at each change. One that
/// is no longer written soon has nobody left who is in the middle of it.
const TEXTS_FOLLOWED: usize = 8;

#[derive(Debug)]
struct Kept {
    entry: Entry,
    /// The change that last touched it.
    changed: u64,
    /// The last one that did more than add to its text.
    replaced: u64,
}

#[derive(Debug, Default)]
pub struct Thread {
    run: u64,
    number: u64,
    entries: BTreeMap<u64, Kept>,
    next: u64,
    removed: Vec<(u64, u64)>,
    /// How long the texts that are written were at each change.
    growth: VecDeque<(u64, Vec<(u64, usize)>)>,
    state: ConversationState,
    state_changed: u64,
    abilities: ConversationAbilities,
    abilities_changed: u64,
    /// What steps gave, when there is more than their entry has.
    outputs: BTreeMap<u64, (String, bool)>,
    /// The entries to be written to the disk.
    to_keep: BTreeSet<u64>,
    /// What is on the disk is of before it was emptied.
    emptied: bool,
}

impl Thread {
    /// A thread that goes on from `entries`, those of the runs before. What
    /// was under way in them is not any more.
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut thread = Self {
            // Another one each time, which is all it is for.
            run: now_ms().max(1),
            number: 1,
            next: 1,
            state_changed: 1,
            abilities_changed: 1,
            ..Self::default()
        };
        // The last one of an identifier is the one that counts.
        for mut entry in entries {
            match &mut entry.what {
                EntryKind::Words { open, .. } => *open = false,
                EntryKind::Step(step)
                    if matches!(step.state, StepState::Running | StepState::Left) =>
                {
                    step.state = StepState::Refused;
                }
                EntryKind::Unknown => continue,
                _ => {}
            }
            thread.next = thread.next.max(entry.id + 1);
            thread.entries.insert(
                entry.id,
                Kept {
                    entry,
                    changed: 1,
                    replaced: 1,
                },
            );
        }
        thread
    }

    pub fn state(&self) -> &ConversationState {
        &self.state
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The number of the last change.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// Changes what is so at the moment, which is a change only if it is
    /// another.
    pub fn change_state(&mut self, change: impl FnOnce(&mut ConversationState)) {
        let mut state = self.state.clone();
        change(&mut state);
        if state != self.state {
            self.state = state;
            self.number += 1;
            self.state_changed = self.number;
        }
    }

    pub fn change_abilities(&mut self, change: impl FnOnce(&mut ConversationAbilities)) {
        let mut abilities = self.abilities.clone();
        change(&mut abilities);
        if abilities != self.abilities {
            self.abilities = abilities;
            self.number += 1;
            self.abilities_changed = self.number;
        }
    }

    pub fn abilities(&self) -> &ConversationAbilities {
        &self.abilities
    }

    /// Adds something at the end, and returns what it is known by.
    pub fn add(&mut self, within: u64, what: EntryKind) -> u64 {
        self.number += 1;
        let id = self.next;
        self.next += 1;
        if let EntryKind::Words { text, open: true } = &what {
            self.growth.push_back((id, vec![(self.number, text.len())]));
            if self.growth.len() > TEXTS_FOLLOWED {
                self.growth.pop_front();
            }
        }
        self.entries.insert(
            id,
            Kept {
                entry: Entry {
                    id,
                    unix_ms: now_ms(),
                    within,
                    what,
                },
                changed: self.number,
                replaced: self.number,
            },
        );
        self.to_keep.insert(id);
        while self.entries.len() > MOST_ENTRIES {
            if let Some((oldest, _)) = self.entries.pop_first() {
                self.outputs.remove(&oldest);
                self.to_keep.remove(&oldest);
            }
        }
        id
    }

    pub fn get(&self, id: u64) -> Option<&EntryKind> {
        self.entries.get(&id).map(|kept| &kept.entry.what)
    }

    /// Changes an entry, which is a change only if it is then another.
    pub fn change(&mut self, id: u64, change: impl FnOnce(&mut EntryKind)) {
        let Some(kept) = self.entries.get_mut(&id) else {
            return;
        };
        let before = kept.entry.what.clone();
        change(&mut kept.entry.what);
        if kept.entry.what == before {
            return;
        }
        self.number += 1;
        kept.changed = self.number;
        // A text that is only closed is not sent again.
        let closes = matches!(
            (&before, &kept.entry.what),
            (
                EntryKind::Words { text: was, open: true },
                EntryKind::Words { text: is, open: false },
            ) if was == is
        );
        if !closes {
            kept.replaced = self.number;
        }
        self.to_keep.insert(id);
    }

    /// Takes out an entry that turned out to be nothing.
    pub fn remove(&mut self, id: u64) {
        if self.entries.remove(&id).is_some() {
            self.number += 1;
            self.removed.push((self.number, id));
            self.outputs.remove(&id);
            self.to_keep.remove(&id);
        }
    }

    /// Takes everything out: what comes next is at the top. Who has some of
    /// it is sent all there is, as of another run, and identifiers go on, so
    /// that none stands for two entries.
    pub fn empty(&mut self) {
        self.run = now_ms().max(self.run + 1);
        self.number += 1;
        self.entries.clear();
        self.removed.clear();
        self.growth.clear();
        self.outputs.clear();
        self.to_keep.clear();
        self.emptied = true;
    }

    /// Whether it was emptied since the last time this was asked: what is on
    /// the disk is then to be replaced, and not added to.
    pub fn take_emptied(&mut self) -> bool {
        std::mem::take(&mut self.emptied)
    }

    /// Adds to the text the agent is writing.
    pub fn write_on(&mut self, id: u64, more: &str) {
        if more.is_empty() {
            return;
        }
        let Some(kept) = self.entries.get_mut(&id) else {
            return;
        };
        let EntryKind::Words { text, .. } = &mut kept.entry.what else {
            return;
        };
        text.push_str(more);
        self.number += 1;
        kept.changed = self.number;
        if let Some((_, growth)) = self.growth.iter_mut().find(|(of, _)| *of == id) {
            growth.push((self.number, text.len()));
        }
        self.to_keep.insert(id);
    }

    /// Notes what a step gave: its start goes with the entry, and the rest
    /// waits for who asks.
    pub fn give_output(&mut self, id: u64, output: &str) {
        let output = output.trim_end();
        let (start, more) = cut(output, OUTPUT_WITH_ENTRY);
        let start = start.to_owned();
        self.change(id, |what| {
            if let EntryKind::Step(step) = what {
                step.output = start;
                step.more_output = more;
            }
        });
        if !more {
            return;
        }
        let (held, cut) = cut(output, OUTPUT_HELD);
        self.outputs.insert(id, (held.to_owned(), cut));
        let mut total: usize = self.outputs.values().map(|(text, _)| text.len()).sum();
        while total > OUTPUTS_HELD
            && let Some((_, (gone, _))) = self.outputs.pop_first()
        {
            total -= gone.len();
        }
    }

    /// All that is held of what a step gave, and whether it gave more.
    pub fn output(&self, id: u64) -> Option<(String, bool)> {
        if let Some((text, cut)) = self.outputs.get(&id) {
            return Some((text.clone(), *cut));
        }
        match self.get(id)? {
            EntryKind::Step(step) => Some((step.output.clone(), step.more_output)),
            _ => None,
        }
    }

    /// What a client that has `seen` of this `run` does not have; `None`
    /// when it has everything.
    pub fn since(&self, run: u64, seen: u64) -> Option<ConversationUpdate> {
        if run != self.run || seen == 0 || seen > self.number {
            return Some(self.whole());
        }
        if seen == self.number {
            return None;
        }
        let mut update = ConversationUpdate {
            run: self.run,
            number: self.number,
            ..ConversationUpdate::default()
        };
        // From the end: what changed is there, and a step that has gone on
        // since long before is rare.
        for kept in self.entries.values().filter(|kept| kept.changed > seen) {
            match self.added_since(kept, seen) {
                Some(added) => update.added.push(added),
                None => update.entries.push(kept.entry.clone()),
            }
        }
        let removed = self.removed.iter().filter(|(number, _)| *number > seen);
        update.removed = removed.map(|(_, id)| *id).collect();
        if self.state_changed > seen {
            update.state = Some(self.state.clone());
        }
        if self.abilities_changed > seen {
            update.abilities = Some(self.abilities.clone());
        }
        Some(update)
    }

    /// What was added to a text since the client saw it, if that is all
    /// that happened to it.
    fn added_since(&self, kept: &Kept, seen: u64) -> Option<TextAdded> {
        let EntryKind::Words { text, open: true } = &kept.entry.what else {
            return None;
        };
        if kept.replaced > seen {
            return None;
        }
        let (_, growth) = self.growth.iter().find(|(id, _)| *id == kept.entry.id)?;
        let at = growth.partition_point(|(number, _)| *number <= seen);
        let (_, had) = *growth.get(at.checked_sub(1)?)?;
        Some(TextAdded {
            entry: kept.entry.id,
            at: had as u64,
            text: text.get(had..)?.to_owned(),
        })
    }

    fn whole(&self) -> ConversationUpdate {
        let entries: Vec<Entry> = self.last_before(u64::MAX, FIRST_ENTRIES);
        ConversationUpdate {
            run: self.run,
            number: self.number,
            whole: true,
            older: self.has_before(&entries),
            entries,
            state: Some(self.state.clone()),
            abilities: Some(self.abilities.clone()),
            ..ConversationUpdate::default()
        }
    }

    /// The entries before one, for a client that looks further back.
    pub fn before(&self, id: u64) -> ConversationUpdate {
        let entries = self.last_before(id, MORE_ENTRIES);
        ConversationUpdate {
            run: self.run,
            older: self.has_before(&entries),
            entries,
            ..ConversationUpdate::default()
        }
    }

    fn last_before(&self, id: u64, most: usize) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self
            .entries
            .range(..id)
            .rev()
            .take(most)
            .map(|(_, kept)| kept.entry.clone())
            .collect();
        entries.reverse();
        entries
    }

    fn has_before(&self, entries: &[Entry]) -> bool {
        entries
            .first()
            .is_some_and(|first| self.entries.range(..first.id).next().is_some())
    }

    /// The entries that changed since the last time this was asked, and that
    /// are not about to change again: those to add to what is on the disk.
    pub fn to_keep(&mut self) -> Vec<Entry> {
        let settled: Vec<u64> = self
            .to_keep
            .iter()
            .copied()
            .filter(|id| self.entries.get(id).is_some_and(is_settled))
            .collect();
        settled
            .into_iter()
            .filter_map(|id| {
                self.to_keep.remove(&id);
                Some(self.entries.get(&id)?.entry.clone())
            })
            .collect()
    }

    /// Every entry, as it is.
    pub fn all(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values().map(|kept| &kept.entry)
    }

    /// The turn is over, or the program is: nothing is under way any more.
    pub fn settle(&mut self, program_ended: bool) {
        let under_way: Vec<u64> = self
            .entries
            .values()
            .rev()
            .take(MORE_ENTRIES)
            .filter(|kept| {
                !is_settled(kept)
                    || program_ended
                        && matches!(&kept.entry.what,
                            EntryKind::Step(step) if step.state == StepState::Left)
            })
            .map(|kept| kept.entry.id)
            .collect();
        let now = now_ms();
        for id in under_way {
            self.change(id, |what| match what {
                EntryKind::Words { open, .. } => *open = false,
                EntryKind::Step(step) => {
                    step.state = StepState::Refused;
                    step.ended_unix_ms = now;
                }
                _ => {}
            });
        }
    }

    /// Ends the turn that is under way, if one is.
    pub fn end_turn(&mut self, how: TurnEnd, words: &str) {
        let began = self.state.turn_unix_ms;
        self.settle(false);
        self.change_state(|state| state.turn_unix_ms = 0);
        if began != 0 {
            let took_ms = now_ms().saturating_sub(began);
            self.add(
                0,
                EntryKind::Ended {
                    how,
                    words: words.to_owned(),
                    took_ms,
                },
            );
        }
    }
}

fn is_settled(kept: &Kept) -> bool {
    match &kept.entry.what {
        EntryKind::Words { open, .. } => !open,
        EntryKind::Step(step) => step.state != StepState::Running,
        _ => true,
    }
}

/// The start of a text, and whether there is more of it.
fn cut(text: &str, most: usize) -> (&str, bool) {
    if text.len() <= most {
        return (text, false);
    }
    (&text[..text.floor_char_boundary(most)], true)
}

/// The time, in milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use gypaete_proto::{SaidByUser, Step};

    use super::*;

    fn words(text: &str, open: bool) -> EntryKind {
        EntryKind::Words {
            text: text.to_owned(),
            open,
        }
    }

    fn said(text: &str) -> EntryKind {
        EntryKind::Said(SaidByUser {
            text: text.to_owned(),
            ..SaidByUser::default()
        })
    }

    #[test]
    fn a_client_is_sent_what_was_added_to_a_text_it_has() {
        let mut thread = Thread::new(Vec::new());
        let id = thread.add(0, words("One", true));
        let first = thread.since(0, 0).expect("everything");
        assert!(first.whole);
        assert_eq!(first.entries.len(), 1);
        assert_eq!(thread.since(first.run, first.number), None);

        thread.write_on(id, " two");
        thread.write_on(id, " three");
        let next = thread.since(first.run, first.number).expect("more");
        assert!(!next.whole);
        assert!(next.entries.is_empty() && next.state.is_none() && next.abilities.is_none());
        let added = TextAdded {
            entry: id,
            at: 3,
            text: " two three".to_owned(),
        };
        assert_eq!(next.added, [added]);

        // One that was there in the middle.
        let middle = thread.since(first.run, first.number + 1).expect("more");
        assert_eq!(middle.added[0].at, 7);
        assert_eq!(middle.added[0].text, " three");
    }

    #[test]
    fn a_text_that_ends_is_sent_whole_once() {
        let mut thread = Thread::new(Vec::new());
        let id = thread.add(0, words("One", true));
        let seen = thread.number();
        thread.write_on(id, " two");
        thread.change(id, |what| *what = words("One two", false));
        let update = thread.since(thread.run, seen).expect("more");
        assert_eq!(update.entries[0].what, words("One two", false));
        assert!(update.added.is_empty());
        let (run, number) = (update.run, update.number);
        assert_eq!(thread.since(run, number), None);
    }

    #[test]
    fn another_run_or_a_number_from_nowhere_gets_everything() {
        let mut thread = Thread::new(Vec::new());
        thread.add(0, said("hello"));
        let (run, number) = (thread.run, thread.number());
        assert!(thread.since(run + 1, number).expect("everything").whole);
        assert!(thread.since(run, number + 10).expect("everything").whole);
    }

    #[test]
    fn the_last_entries_come_first_and_the_others_when_asked() {
        let mut thread = Thread::new(Vec::new());
        for number in 0..FIRST_ENTRIES + 5 {
            thread.add(0, said(&number.to_string()));
        }
        let first = thread.since(0, 0).expect("everything");
        assert!(first.older);
        assert_eq!(first.entries.len(), FIRST_ENTRIES);
        let before = thread.before(first.entries[0].id);
        assert!(!before.older);
        assert_eq!(before.entries.len(), 5);
        assert_eq!(before.entries[4].id + 1, first.entries[0].id);
    }

    #[test]
    fn who_has_some_of_what_was_emptied_is_told_that_nothing_is_left() {
        let mut thread = Thread::new(Vec::new());
        let words = |text: &str| EntryKind::Words {
            text: text.to_owned(),
            open: false,
        };
        let before = thread.add(0, words("before"));
        let had = thread.since(0, 0).expect("everything");
        assert!(!thread.take_emptied());
        thread.empty();
        let update = thread.since(had.run, had.number).expect("it changed");
        assert!(update.whole && update.entries.is_empty() && !update.older);
        assert!(thread.to_keep().is_empty());
        assert!(thread.take_emptied() && !thread.take_emptied());
        assert!(thread.add(0, words("after")) > before);
        let update = thread.since(update.run, update.number).expect("more");
        assert!(!update.whole);
        assert_eq!(update.entries.len(), 1);
    }

    #[test]
    fn a_long_output_is_cut_and_read_apart() {
        let mut thread = Thread::new(Vec::new());
        let id = thread.add(0, EntryKind::Step(Step::default()));
        // In characters of several bytes, of which none is cut in two.
        let output = "é".repeat(OUTPUT_WITH_ENTRY);
        thread.give_output(id, &output);
        let Some(EntryKind::Step(step)) = thread.get(id) else {
            panic!("a step");
        };
        assert!(step.more_output && step.output.len() <= OUTPUT_WITH_ENTRY);
        assert_eq!(thread.output(id), Some((output, false)));
        thread.give_output(id, "short\n");
        assert_eq!(
            thread.output(99),
            None,
            "nothing is said of what is not there"
        );
    }

    #[test]
    fn only_what_is_settled_is_written_and_what_was_under_way_is_over_when_read() {
        let mut thread = Thread::new(Vec::new());
        let text = thread.add(0, words("One", true));
        let running = thread.add(
            0,
            EntryKind::Step(Step {
                state: StepState::Running,
                ..Step::default()
            }),
        );
        thread.add(0, said("hello"));
        assert_eq!(thread.to_keep().len(), 1);
        assert!(thread.to_keep().is_empty());
        thread.change(text, |what| *what = words("One", false));
        assert_eq!(thread.to_keep().len(), 1);

        let again = Thread::new(thread.all().cloned().collect());
        let Some(EntryKind::Step(step)) = again.get(running) else {
            panic!("a step");
        };
        assert_eq!(step.state, StepState::Refused);
        assert_eq!(again.next, thread.next);
    }

    #[test]
    fn a_turn_that_ends_leaves_nothing_under_way() {
        let mut thread = Thread::new(Vec::new());
        thread.change_state(|state| state.turn_unix_ms = now_ms());
        let text = thread.add(0, words("One", true));
        thread.end_turn(TurnEnd::Interrupted, "");
        assert_eq!(thread.get(text), Some(&words("One", false)));
        assert_eq!(thread.state().turn_unix_ms, 0);
        let last = thread.all().last().expect("an end");
        assert!(matches!(
            last.what,
            EntryKind::Ended {
                how: TurnEnd::Interrupted,
                ..
            }
        ));
        // A turn that did not begin does not end.
        let number = thread.number();
        thread.end_turn(TurnEnd::Done, "");
        assert_eq!(thread.number(), number);
    }
}
