//! The status of the agent in a session, from what the agent reports.
//!
//! An agent says what happens to it, one event at a time, and the events of
//! its sub-agents arrive mixed with its own. The status is what remains true
//! whatever the order: the session waits as long as one wait is not over,
//! and otherwise it is what the last turn event said. A turn that ended with
//! tasks still running in the background is not the end of the work: the
//! agent goes on once they are over.

use gypaete_proto::{AgentEvent, AgentEventKind, Status};

/// How many waits are kept. An agent has a few sub-agents at most; past
/// this, the oldest wait is forgotten rather than the memory left to grow.
const MAX_WAITS: usize = 32;

/// How much of a detail is kept, in characters: it is a line in a list.
const MAX_DETAIL_CHARS: usize = 200;

/// How much of a key is kept, in characters.
const MAX_KEY_CHARS: usize = 64;

/// How much of the name of a model is kept, in characters.
const MAX_MODEL_CHARS: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct Tracker {
    /// What the last turn event said: none, idle, working or done.
    turn: Status,
    turn_detail: String,
    /// How many tasks the agent waits for since its turn ended. None once a
    /// turn has started: how that one ends says what is left.
    background_tasks: u32,
    /// Who cannot go on without the user, the latest last.
    waits: Vec<Wait>,
    /// The model the agent last said it runs; empty while it said none.
    model: String,
}

#[derive(Debug)]
struct Wait {
    key: String,
    detail: String,
}

impl Tracker {
    /// The status, and the few words that go with it.
    pub(crate) fn status(&self) -> (Status, &str) {
        match self.waits.last() {
            Some(wait) => (Status::Waiting, &wait.detail),
            None => (self.turn, &self.turn_detail),
        }
    }

    /// How many tasks run in the background of an agent that is at rest
    /// otherwise.
    pub(crate) fn background_tasks(&self) -> u32 {
        if self.waits.is_empty() {
            self.background_tasks
        } else {
            0
        }
    }

    /// The model the agent last said it runs: what it said last is what it
    /// runs now, whatever the event was.
    pub(crate) fn model(&self) -> &str {
        &self.model
    }

    pub(crate) fn apply(&mut self, event: AgentEvent) {
        if !event.model.is_empty() {
            self.model = line(&event.model, MAX_MODEL_CHARS);
        }
        let detail = line(&event.detail, MAX_DETAIL_CHARS);
        let key = line(&event.key, MAX_KEY_CHARS);
        match event.kind {
            AgentEventKind::Started => self.turn(Status::Idle, detail),
            AgentEventKind::TurnStarted => self.turn(Status::Working, detail),
            AgentEventKind::Active => {
                // Said at every step of the work: only the first one is news.
                if self.turn != Status::Working || self.background_tasks > 0 {
                    self.turn = Status::Working;
                    self.turn_detail = detail;
                    self.background_tasks = 0;
                }
            }
            // The agent says of itself that something waits, and not what,
            // when one of its sub-agents already said it: once that one is
            // answered, nothing would end this second wait.
            AgentEventKind::Blocked
                if key.is_empty() && detail.is_empty() && !self.waits.is_empty() => {}
            AgentEventKind::Blocked => {
                // The same key waits for one thing at a time, and a wait
                // said twice keeps what was said of it the first time.
                let previous = self
                    .waits
                    .iter()
                    .position(|wait| wait.key == key)
                    .map(|at| self.waits.remove(at));
                let detail = match previous {
                    Some(previous) if detail.is_empty() => previous.detail,
                    _ => detail,
                };
                if self.waits.len() >= MAX_WAITS {
                    self.waits.remove(0);
                }
                self.waits.push(Wait { key, detail });
            }
            AgentEventKind::Unblocked => self.waits.retain(|wait| wait.key != key),
            AgentEventKind::TurnEnded => {
                self.waits.retain(|wait| wait.key != key);
                self.background_tasks = event.background_tasks;
                self.turn = match event.background_tasks {
                    0 => Status::Done,
                    _ => Status::Working,
                };
                self.turn_detail = detail;
            }
            AgentEventKind::Ended => *self = Self::default(),
            // From a newer version: nothing this one can do with it.
            AgentEventKind::Unknown => {}
        }
    }

    /// A turn event that ends every wait.
    fn turn(&mut self, status: Status, detail: String) {
        self.waits.clear();
        self.turn = status;
        self.turn_detail = detail;
        self.background_tasks = 0;
    }
}

/// The text as one line of at most `max` characters: it comes from outside
/// and ends up in lists and notifications.
fn line(text: &str, max: usize) -> String {
    let mut line = String::new();
    let mut count = 0;
    let mut space = false;
    for character in text.trim().chars() {
        if character.is_whitespace() || character.is_control() {
            space = true;
            continue;
        }
        if count + usize::from(space) + 1 > max {
            line.push('…');
            break;
        }
        if space {
            line.push(' ');
            count += 1;
            space = false;
        }
        line.push(character);
        count += 1;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: AgentEventKind) -> AgentEvent {
        AgentEvent::new(kind)
    }

    fn after(events: Vec<AgentEvent>) -> (Status, String) {
        let mut tracker = Tracker::default();
        for event in events {
            tracker.apply(event);
        }
        let (status, detail) = tracker.status();
        (status, detail.to_owned())
    }

    use AgentEventKind::{Active, Blocked, Ended, Started, TurnEnded, TurnStarted, Unblocked};

    #[test]
    fn nothing_is_known_until_the_agent_speaks() {
        assert_eq!(after(vec![]), (Status::None, String::new()));
    }

    #[test]
    fn a_turn_goes_from_idle_to_working_to_done() {
        assert_eq!(after(vec![event(Started)]).0, Status::Idle);
        assert_eq!(
            after(vec![event(Started), event(TurnStarted)]).0,
            Status::Working
        );
        assert_eq!(
            after(vec![
                event(Started),
                event(TurnStarted),
                event(Active),
                event(TurnEnded).detail("All tests pass."),
            ]),
            (Status::Done, "All tests pass.".to_owned())
        );
    }

    #[test]
    fn the_model_is_the_last_one_told() {
        let model = |events: Vec<AgentEvent>| {
            let mut tracker = Tracker::default();
            for event in events {
                tracker.apply(event);
            }
            tracker.model().to_owned()
        };
        assert_eq!(model(vec![event(TurnStarted)]), "");
        // An event that does not tell it leaves it as it was.
        assert_eq!(
            model(vec![
                event(Started).model("claude-haiku-5-5"),
                event(TurnStarted),
                event(TurnEnded).model("claude-sonnet-5-5"),
                event(TurnStarted),
            ]),
            "claude-sonnet-5-5"
        );
        // An agent that is gone runs nothing.
        assert_eq!(
            model(vec![event(Started).model("claude-haiku-5-5"), event(Ended)]),
            ""
        );
    }

    #[test]
    fn a_wait_lasts_until_it_is_answered() {
        let asked = vec![
            event(TurnStarted),
            event(Active),
            event(Blocked).detail("Bash: run the tests"),
        ];
        assert_eq!(
            after(asked.clone()),
            (Status::Waiting, "Bash: run the tests".to_owned())
        );

        // Being at work does not answer anything.
        let mut busy = asked.clone();
        busy.push(event(Active));
        assert_eq!(after(busy).0, Status::Waiting);

        let mut answered = asked;
        answered.push(event(Unblocked));
        assert_eq!(after(answered), (Status::Working, String::new()));
    }

    #[test]
    fn a_wait_said_twice_keeps_its_first_words() {
        assert_eq!(
            after(vec![
                event(TurnStarted),
                event(Blocked).detail("Which color do you prefer?"),
                event(Blocked),
            ]),
            (Status::Waiting, "Which color do you prefer?".to_owned())
        );
        // A new question replaces the previous one.
        assert_eq!(
            after(vec![
                event(TurnStarted),
                event(Blocked).detail("Write: a.txt"),
                event(Blocked).detail("Write: b.txt"),
                event(Unblocked),
            ])
            .0,
            Status::Working
        );
    }

    #[test]
    fn what_a_sub_agent_does_never_hides_that_another_waits() {
        let both = vec![
            event(TurnStarted),
            event(Blocked).key("one").detail("Bash: rm -r build"),
            event(Blocked).key("two").detail("Edit: main.rs"),
        ];
        let mut first_answered = both.clone();
        first_answered.push(event(Unblocked).key("two"));
        assert_eq!(
            after(first_answered.clone()),
            (Status::Waiting, "Bash: rm -r build".to_owned())
        );
        // The agent itself going on, or ending its turn, changes nothing to
        // the sub-agent that waits.
        first_answered.push(event(Unblocked));
        first_answered.push(event(TurnEnded));
        assert_eq!(after(first_answered.clone()).0, Status::Waiting);
        first_answered.push(event(Unblocked).key("one"));
        assert_eq!(after(first_answered).0, Status::Done);
    }

    #[test]
    fn a_wait_after_the_turn_returns_to_done() {
        assert_eq!(
            after(vec![
                event(TurnStarted),
                event(TurnEnded).detail("Started the build in the background."),
                event(Blocked).key("background"),
                event(Unblocked).key("background"),
            ]),
            (
                Status::Done,
                "Started the build in the background.".to_owned()
            )
        );
    }

    #[test]
    fn a_turn_that_leaves_tasks_running_is_not_the_end() {
        let mut tracker = Tracker::default();
        let mut after = |event| {
            tracker.apply(event);
            let (status, detail) = tracker.status();
            (status, detail.to_owned(), tracker.background_tasks())
        };
        let working = |detail: &str, tasks| (Status::Working, detail.to_owned(), tasks);
        let left = |tasks, detail: &str| event(TurnEnded).background_tasks(tasks).detail(detail);

        after(event(TurnStarted));
        assert_eq!(
            after(left(2, "2 background tasks")),
            working("2 background tasks", 2)
        );
        // One of them ends, which wakes the agent; the other still runs.
        assert_eq!(after(event(TurnStarted)), working("", 0));
        assert_eq!(
            after(left(1, "in background: Build it")),
            working("in background: Build it", 1)
        );
        // A sub-agent that waits for the user comes first, and is where it
        // was once it is answered.
        let asks = event(Blocked).key("one").detail("Bash: rm -r build");
        assert_eq!(
            after(asks),
            (Status::Waiting, "Bash: rm -r build".to_owned(), 0)
        );
        assert_eq!(
            after(event(Unblocked).key("one")),
            working("in background: Build it", 1)
        );
        assert_eq!(after(event(Active)), working("", 0));
        assert_eq!(
            after(left(0, "All done.")),
            (Status::Done, "All done.".to_owned(), 0)
        );
    }

    #[test]
    fn a_wait_without_words_adds_nothing_to_that_of_a_sub_agent() {
        // As Claude Code 2.1.347 has it when a sub-agent in the background
        // asks for a permission: the notification is of Claude Code itself.
        let asked = vec![
            event(TurnStarted),
            event(Blocked).key("one").detail("Bash: touch a.txt"),
            event(TurnEnded)
                .background_tasks(1)
                .detail("in background: Touch"),
            event(Blocked),
        ];
        assert_eq!(
            after(asked.clone()),
            (Status::Waiting, "Bash: touch a.txt".to_owned())
        );
        let mut answered = asked;
        answered.push(event(Unblocked).key("one"));
        assert_eq!(
            after(answered),
            (Status::Working, "in background: Touch".to_owned())
        );
    }

    #[test]
    fn a_new_request_ends_every_wait() {
        for fresh in [Started, TurnStarted, Ended] {
            let (status, _) = after(vec![
                event(TurnStarted),
                event(Blocked).key("one"),
                event(Blocked),
                event(fresh),
            ]);
            assert_ne!(status, Status::Waiting, "{fresh:?}");
        }
        assert_eq!(
            after(vec![event(TurnStarted), event(Ended)]),
            (Status::None, String::new())
        );
    }

    #[test]
    fn work_without_a_request_is_work() {
        assert_eq!(
            after(vec![event(TurnEnded).detail("Done."), event(Active)]),
            (Status::Working, String::new())
        );
    }

    #[test]
    fn an_unknown_event_changes_nothing() {
        assert_eq!(
            after(vec![event(TurnStarted), event(AgentEventKind::Unknown)]).0,
            Status::Working
        );
    }

    #[test]
    fn details_are_one_short_line() {
        assert_eq!(line("  two\n\tlines\u{1b}[31m  ", 200), "two lines [31m");
        assert_eq!(line("", 200), "");
        assert_eq!(line("abcdef", 6), "abcdef");
        assert_eq!(line("abcdefg", 6), "abcdef…");
        assert_eq!(line("ab cdefg", 6), "ab cde…");
        assert_eq!(line("éèàùçô!", 6), "éèàùçô…");
    }

    #[test]
    fn waits_do_not_pile_up() {
        let mut tracker = Tracker::default();
        for index in 0..1_000 {
            tracker.apply(event(Blocked).key(format!("agent-{index}")));
        }
        assert_eq!(tracker.waits.len(), MAX_WAITS);
        assert_eq!(tracker.waits[0].key, "agent-968");
    }
}
