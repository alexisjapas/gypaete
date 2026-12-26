//! Whose size a session has (ADR 0068): that of the client the user acts
//! in, among all those that show it.
//!
//! The host says each time the size changes, in the order it was asked, and
//! says nothing when it is asked for the size it has. That is enough to know
//! whether the last word was that of this client.

use gypaete_proto::Resize;
use gypaete_term::GridSize;

/// What this client has of the size of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    /// The session has the size this client gave it, or nobody gave it
    /// another one since the client opened it.
    Yes,
    /// It was asked for the size of this client and has not said yet that
    /// it has it. What it says meanwhile is about what was asked before.
    Asked,
    /// Another client gave it its size, or this one only looks on.
    No,
}

/// What a client had of the size of a session, for it to go on the same over
/// another connection. The default is a client that only looks on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Holding {
    /// The size the session had from this client.
    held: Option<GridSize>,
    /// The user acted, and the session was lost before it answered.
    asked: bool,
}

#[derive(Debug)]
pub(crate) struct Sizing {
    /// The size of the session, as it was last told.
    size: GridSize,
    /// The room this client has for it, once it is known.
    room: Option<Resize>,
    holds: Holds,
}

impl Sizing {
    /// Of a client that opens a session of this size: it is to have the size
    /// of the client.
    pub(crate) fn new(size: GridSize) -> Self {
        Self {
            size,
            room: None,
            holds: Holds::Yes,
        }
    }

    /// Goes on as `before`, unless the session has another size than it had
    /// then: another client took it meanwhile.
    pub(crate) fn resume(&mut self, before: Holding) {
        let is_ours = before.asked || before.held == Some(self.size);
        self.holds = if is_ours { Holds::Yes } else { Holds::No };
    }

    pub(crate) fn holding(&self) -> Holding {
        Holding {
            held: (self.holds == Holds::Yes).then_some(self.size),
            asked: self.holds == Holds::Asked,
        }
    }

    /// The client has this much room. Returns what to ask the session for:
    /// nothing while it has the size of another client.
    pub(crate) fn has_room(&mut self, room: Resize) -> Option<Resize> {
        let before = self.room.replace(room);
        if before == Some(room) {
            return None;
        }
        if self.holds == Holds::No {
            // One that only looks on, and finds the session at its own
            // size, has nothing to take.
            if before.is_none() && room.size == self.size {
                self.holds = Holds::Yes;
            }
            return None;
        }
        self.ask(room)
    }

    /// The user acts in this client. Returns what to ask the session for:
    /// nothing when it has the size of this client already.
    pub(crate) fn take(&mut self) -> Option<Resize> {
        let room = match self.room {
            Some(room) if room.size != self.size && self.holds != Holds::Asked => room,
            _ => {
                if self.holds == Holds::No {
                    self.holds = Holds::Yes;
                }
                return None;
            }
        };
        self.ask(room)
    }

    fn ask(&mut self, room: Resize) -> Option<Resize> {
        // While something else that was asked is on its way, the session
        // says that it has it, and then that it has this.
        if room.size != self.size {
            self.holds = Holds::Asked;
        }
        Some(room)
    }

    /// The session said its size.
    pub(crate) fn told(&mut self, size: GridSize) {
        let changed = std::mem::replace(&mut self.size, size) != size;
        match self.room {
            Some(room) if room.size == size => self.holds = Holds::Yes,
            Some(_) if changed && self.holds == Holds::Yes => self.holds = Holds::No,
            _ => {}
        }
    }

    /// Whether the session has the size of another client, which is not
    /// that of this one.
    pub(crate) fn is_taken(&self) -> bool {
        self.holds == Holds::No && self.room.is_some_and(|room| room.size != self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: GridSize = GridSize {
        cols: 200,
        rows: 50,
    };
    const LAPTOP: GridSize = GridSize {
        cols: 120,
        rows: 30,
    };

    fn room(size: GridSize) -> Resize {
        Resize {
            size,
            cell_pixels: (9, 18),
        }
    }

    /// The client of the desktop computer, whose size the session has.
    fn at_the_desk() -> Sizing {
        let mut sizing = Sizing::new(GridSize::new(80, 24));
        assert_eq!(sizing.has_room(room(DESKTOP)), Some(room(DESKTOP)));
        sizing.told(DESKTOP);
        assert!(!sizing.is_taken());
        sizing
    }

    #[test]
    fn a_session_that_another_client_took_is_taken_back_when_the_user_acts() {
        let mut desk = at_the_desk();
        // Nothing to ask while it has the size of this client.
        assert_eq!(desk.take(), None);
        assert_eq!(desk.has_room(room(DESKTOP)), None);

        desk.told(LAPTOP);
        assert!(desk.is_taken());
        // Another room is noted, and only asked for once the user acts.
        let smaller = room(GridSize::new(180, 50));
        assert_eq!(desk.has_room(smaller), None);
        assert!(desk.is_taken());
        assert_eq!(desk.take(), Some(smaller));
        assert!(!desk.is_taken());
        // Once: the keys that follow do not ask again.
        assert_eq!(desk.take(), None);
        desk.told(smaller.size);
        assert_eq!(desk.take(), None);
        assert!(!desk.is_taken());
    }

    #[test]
    fn what_was_asked_before_is_not_taken_for_the_word_of_another() {
        // An edge that is dragged there and back, faster than the session
        // answers.
        let mut desk = at_the_desk();
        let (narrow, narrower) = (GridSize::new(190, 50), GridSize::new(180, 50));
        assert!(desk.has_room(room(narrow)).is_some());
        assert!(desk.has_room(room(narrower)).is_some());
        assert!(desk.has_room(room(DESKTOP)).is_some());
        for size in [narrow, narrower] {
            desk.told(size);
            assert!(!desk.is_taken());
            assert_eq!(desk.take(), None);
        }
        desk.told(DESKTOP);
        assert!(!desk.is_taken());
        desk.told(LAPTOP);
        assert!(desk.is_taken());
    }

    #[test]
    fn the_last_of_two_clients_that_act_at_once_has_it() {
        // The other one was heard first: its size comes before ours.
        let mut desk = at_the_desk();
        desk.told(LAPTOP);
        assert!(desk.take().is_some());
        desk.told(GridSize::new(100, 20));
        assert!(!desk.is_taken());
        desk.told(DESKTOP);
        assert!(!desk.is_taken());

        // And the other way round.
        desk.told(LAPTOP);
        assert!(desk.take().is_some());
        desk.told(DESKTOP);
        desk.told(LAPTOP);
        assert!(desk.is_taken());
    }

    #[test]
    fn a_client_that_is_connected_again_takes_nothing_from_another() {
        let mut desk = at_the_desk();
        let after = |sizing: &Sizing, size| {
            let mut again = Sizing::new(size);
            again.resume(sizing.holding());
            let asked = again.has_room(room(DESKTOP));
            (asked.is_some(), again.is_taken())
        };
        // Nobody else came: it goes on as it was.
        assert_eq!(after(&desk, DESKTOP), (true, false));
        // The laptop took the session while the connection was lost, or
        // before.
        assert_eq!(after(&desk, LAPTOP), (false, true));
        desk.told(LAPTOP);
        assert_eq!(after(&desk, LAPTOP), (false, true));
        // The user acted, and the session never heard of it.
        assert!(desk.take().is_some());
        assert_eq!(after(&desk, LAPTOP), (true, false));
    }

    #[test]
    fn a_client_that_looks_on_follows_its_room_when_the_size_is_its_own() {
        let mut desk = Sizing::new(DESKTOP);
        desk.resume(Holding::default());
        assert_eq!(desk.has_room(room(DESKTOP)), None);
        assert!(!desk.is_taken());
        assert!(desk.has_room(room(LAPTOP)).is_some());
    }

    #[test]
    fn the_user_can_act_before_the_room_is_known() {
        let mut laptop = Sizing::new(DESKTOP);
        laptop.resume(Holding::default());
        assert_eq!(laptop.take(), None);
        assert_eq!(laptop.has_room(room(LAPTOP)), Some(room(LAPTOP)));
    }
}
