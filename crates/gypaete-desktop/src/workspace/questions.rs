//! What waits for the user (ADR 0043): what agents ask them, and the points
//! they follow. The daemon keeps all of it. The window lists it on the right
//! side, and keeps what was chosen and not sent.

mod view;

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyDownEvent, ListAlignment,
    ListState, Pixels, Subscription, Window, prelude::*, px,
};
use gypaete_client::{
    self as client, Client, ClientError, Document, FollowUp, QueryAnswer, Question, QuestionChange,
    QuestionList, QuestionStep, SessionId, SessionInfo,
};

use super::beside::{Extent, Side};
use super::look::Look;
use super::{Said, Workspace};
use crate::drafts::{self, Drafts};
use crate::places::{self, Place};
use crate::prose::{self, Block, Words};
use crate::status::Mark;
use crate::text_box::{Inks, TextBox, TextBoxEvent};
use crate::{describe, status};

/// How far beyond the page the blocks of a document are laid out.
const BEYOND: Pixels = px(800.);

/// One line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Item {
    Question(u64),
    Point(u64),
}

/// What the window counts as waiting: an agent that cannot go on, or one that
/// asks something.
#[derive(Clone, Debug)]
pub(super) struct Waits {
    /// Where it is asked, which may be closed since.
    session: Option<SessionId>,
    question: Option<u64>,
}

/// A box that is written in, and what keeps the window listening to it.
struct Writing {
    text: Entity<TextBox>,
    _subscription: Subscription,
}

/// The question that is shown, laid out.
struct Shown {
    question: u64,
    context: Vec<Block>,
    queries: Vec<ShownQuery>,
    /// A box for each query, while they can be answered.
    notes: Vec<Writing>,
}

struct ShownQuery {
    text: Words,
    why: Vec<Block>,
    choices: Vec<Words>,
}

/// The document of a question, while it is read.
struct Reading {
    question: u64,
    name: String,
    /// `None` until the daemon gave it.
    text: Option<Result<(Vec<Block>, ListState), String>>,
}

pub(super) struct Questions {
    pub(super) list: QuestionList,
    /// The daemon gave the list once: what is new from then on is news.
    known: bool,
    /// Why it could not be had the last time.
    refused: Option<String>,
    /// It is being asked for, and is to be again: it changed since.
    listing: bool,
    listing_again: bool,
    /// The panel is on the side.
    pub(super) open: bool,
    /// It lists what is about every project, and not that of the place that
    /// is shown alone.
    everywhere: bool,
    /// What is over is listed too.
    unfolded: bool,
    chosen: Option<Item>,
    shown: Option<Shown>,
    drafts: Drafts,
    /// What the daemon was told of, and has not answered.
    sending: HashSet<Item>,
    /// A point that is being written down.
    adding: Option<Writing>,
    reading: Option<Reading>,
    focus_handle: FocusHandle,
    /// What had the keys last in the panel.
    last_focus: Option<FocusHandle>,
}

impl Questions {
    pub(super) fn new(drafts: Drafts, cx: &mut App) -> Self {
        Self {
            list: QuestionList::default(),
            known: false,
            refused: None,
            listing: false,
            listing_again: false,
            open: false,
            everywhere: false,
            unfolded: false,
            chosen: None,
            shown: None,
            drafts,
            sending: HashSet::new(),
            adding: None,
            reading: None,
            focus_handle: cx.focus_handle(),
            last_focus: None,
        }
    }

    /// What was chosen and not sent, for the next window.
    pub(super) fn drafts(&self) -> Drafts {
        self.drafts.clone()
    }

    fn question(&self, id: u64) -> Option<&Question> {
        self.list.questions.iter().find(|known| known.id == id)
    }

    fn point(&self, id: u64) -> Option<&FollowUp> {
        self.list.follow_ups.iter().find(|known| known.id == id)
    }

    fn handles(&self, cx: &App) -> Vec<FocusHandle> {
        let notes = self.shown.iter().flat_map(|shown| &shown.notes);
        let boxes = notes.chain(&self.adding);
        boxes
            .map(|writing| writing.text.focus_handle(cx))
            .chain([self.focus_handle.clone()])
            .collect()
    }

    /// Takes note of what has the keys in the panel. Returns whether
    /// something does.
    pub(super) fn note_focus(&mut self, window: &Window, cx: &App) -> bool {
        let focused = self
            .handles(cx)
            .into_iter()
            .find(|handle| handle.is_focused(window));
        let is_focused = focused.is_some();
        if is_focused {
            self.last_focus = focused;
        }
        is_focused
    }

    /// What has the keys when they are for the panel: what had them last, if
    /// it is still there.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        let last = self.last_focus.clone();
        last.filter(|last| self.handles(cx).contains(last))
            .unwrap_or_else(|| self.focus_handle.clone())
    }
}

fn now_unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

/// How long ago something was, as short as it can be said.
fn age(then: u64, now: u64) -> String {
    let minutes = now.saturating_sub(then) / 60_000;
    match (minutes, minutes / 60, minutes / 60 / 24) {
        (0, ..) => "now".to_owned(),
        (minutes, 0, _) => format!("{minutes} min"),
        (_, hours, 0) => format!("{hours} h"),
        (_, _, 1) => "1 day".to_owned(),
        (_, _, days) => format!("{days} days"),
    }
}

/// What is said of the questions that are left open by what the user is about
/// to close or remove. Nothing when there are none.
pub(super) fn left_open(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => {
            "It asks you something that you have not answered: that stays in Questions. ".to_owned()
        }
        _ => format!(
            "It asks you {count} things that you have not answered: they stay in Questions. "
        ),
    }
}

/// The same, of several worktrees that go at once.
pub(super) fn left_open_by_several(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => "One of them asks you something that you have not answered: that stays in Questions. "
            .to_owned(),
        _ => format!(
            "They ask you {count} things that you have not answered: they stay in Questions. "
        ),
    }
}

/// Where the user has a question in front of them, in the active window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sight {
    /// The panel lists it.
    Listed,
    /// The panel opens for it.
    Opens,
    /// It has to be told.
    Elsewhere,
}

/// What the user can do so that an agent is given their answer.
enum Way<'a> {
    /// The agent that asked is there.
    Agent(&'a SessionInfo),
    /// Its session is, with nothing in it that can be written to.
    Unable,
    /// Its session is gone.
    Gone,
}

impl Workspace {
    // ------------------------------------------------------------- Listing

    /// Asks the daemon for what waits for the user, away from the UI thread.
    pub(super) fn list_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.questions.listing {
            self.questions.listing_again = true;
            return;
        }
        self.questions.listing = true;
        let listing = cx.background_spawn(async move { client.list_questions() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.questions.listing = false;
                match listed {
                    Ok(list) => this.take_questions(list, window, cx),
                    Err(error) if error.is_unsupported() => {
                        this.questions.refused = Some(
                            "the daemon that runs is older than this window, and does not know \
                             of questions. Restart it: the sessions keep running"
                                .to_owned(),
                        );
                    }
                    Err(error) => this.questions.refused = Some(describe(&error)),
                }
                if std::mem::take(&mut this.questions.listing_again) {
                    this.list_questions(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn take_questions(&mut self, list: QuestionList, window: &mut Window, cx: &mut Context<Self>) {
        let questions = &mut self.questions;
        questions.refused = None;
        let is_first = !std::mem::replace(&mut questions.known, true);
        let before = std::mem::replace(&mut questions.list, list);
        drafts::settle(&mut questions.drafts, &before, &questions.list);
        let is_new =
            |question: &&Question| !before.questions.iter().any(|known| known.id == question.id);
        let news: Vec<Question> = questions
            .list
            .questions
            .iter()
            .filter(|question| !is_first && question.is_open())
            .filter(is_new)
            .cloned()
            .collect();
        // What it replaces is what was shown.
        if let Some(Item::Question(chosen)) = questions.chosen
            && questions.question(chosen).is_none()
            && let Some(old) = before.questions.iter().find(|known| known.id == chosen)
            && let Some(again) = news
                .iter()
                .find(|new| new.session == old.session && new.title == old.title)
        {
            questions.chosen = Some(Item::Question(again.id));
        }
        for question in &news {
            self.tell_of_question(question, window, cx);
        }
        self.attend(window, cx);
    }

    /// An agent asks something: the panel opens in front of the terminal it
    /// asks from, and the user is told through the system when they do not
    /// have it before them.
    fn tell_of_question(
        &mut self,
        question: &Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = &question.session else {
            return;
        };
        if window.is_window_active() {
            match self.sight_of(session, &question.repository) {
                Sight::Listed => return,
                Sight::Opens => {
                    self.open_questions(Some(Item::Question(question.id)), window, cx);
                    return;
                }
                Sight::Elsewhere => {}
            }
        }
        if let Some(info) = self.session(session) {
            let place = Place::of(info);
            self.tell_of_session(client::asks(info, question), &place, cx);
        }
    }

    /// The sessions whose questions the user is shown as they are asked: the
    /// panel lists them, or opens for them.
    pub(crate) fn shows_questions_of(&self, window: &Window) -> Vec<SessionId> {
        if !window.is_window_active() {
            return Vec::new();
        }
        let sessions = self.sessions.iter();
        sessions
            .filter(|known| self.sight_of(&known.id, &known.repository) != Sight::Elsewhere)
            .map(|known| known.id.clone())
            .collect()
    }

    /// Where a user of this window has what the agent of a session asks.
    fn sight_of(&self, session: &SessionId, repository: &str) -> Sight {
        if self.side() == Some(Side::Questions) && self.lists(repository) {
            return Sight::Listed;
        }
        let on_screen =
            self.selected() == Some(session) || self.panes().iter().any(|pane| pane.id == *session);
        let is_asking = self.prompt.is_some()
            || self.naming.is_some()
            || self.renaming.is_some()
            || self.said.is_some()
            || self.menu.is_some();
        let opens = on_screen
            && !is_asking
            && !self.in_settings
            && self.side().is_none()
            && self.beside.extent() == Extent::Beside;
        if opens {
            Sight::Opens
        } else {
            Sight::Elsewhere
        }
    }

    // ----------------------------------------------------- What is listed

    /// Whether the panel lists what is about a project.
    fn lists(&self, repository: &str) -> bool {
        self.questions.everywhere || self.place.repository == repository
    }

    /// How many questions of a project wait for an answer.
    pub(super) fn asked_in(&self, repository: &str) -> usize {
        self.open_questions_where(|question| question.repository == repository)
    }

    /// The questions that wait for an answer in a place, the oldest first.
    pub(super) fn questions_of(&self, place: &Place) -> Vec<&Question> {
        let questions = self.questions.list.questions.iter();
        questions
            .filter(|question| {
                question.is_open()
                    && question.repository == place.repository
                    && question.worktree == place.worktree
            })
            .collect()
    }

    /// All that waits for the user: the agents that cannot go on, then what
    /// the others ask, once for each. A question whose session was closed
    /// waits all the same, as the icon counts them.
    pub(super) fn what_waits(&self) -> Vec<Waits> {
        let blocked = self
            .sessions
            .iter()
            .filter(|session| status::mark(session) == Mark::Waiting);
        let mut waits: Vec<Waits> = blocked
            .map(|session| Waits {
                session: Some(session.id.clone()),
                question: None,
            })
            .collect();
        let questions = self.questions.list.questions.iter();
        for question in questions.filter(|question| question.is_open()) {
            if waits.iter().all(|known| known.session != question.session) {
                waits.push(Waits {
                    session: question.session.clone(),
                    question: Some(question.id),
                });
            }
        }
        waits
    }

    /// Which of those the window shows.
    pub(super) fn which_waits(&self, waits: &[Waits]) -> Option<usize> {
        let shown = match self.questions.chosen {
            Some(Item::Question(id)) if self.side() == Some(Side::Questions) => Some(id),
            _ => None,
        };
        let asked = |one: &Waits| shown.is_some() && one.question == shown;
        let selected =
            |one: &Waits| one.session.is_some() && one.session.as_ref() == self.selected();
        let mut both = waits.iter();
        both.position(asked)
            .or_else(|| waits.iter().position(selected))
    }

    /// Shows one of those: its terminal, and what it asks.
    pub(super) fn go_to_what_waits(
        &mut self,
        one: &Waits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = one.session.clone();
        if let Some(session) = there.filter(|id| self.session(id).is_some()) {
            self.select(session, window, cx);
        }
        if let Some(question) = one.question {
            self.open_questions(Some(Item::Question(question)), window, cx);
        }
    }

    pub(super) fn open_questions_where(&self, is_it: impl Fn(&Question) -> bool) -> usize {
        let questions = self.questions.list.questions.iter();
        questions
            .filter(|question| question.is_open() && is_it(question))
            .count()
    }

    /// The questions that are not over, in the order they were asked.
    fn pending(&self) -> impl Iterator<Item = &Question> {
        let questions = self.questions.list.questions.iter();
        questions.filter(|question| !question.step.is_over() && self.lists(&question.repository))
    }

    fn to_follow(&self) -> impl Iterator<Item = &FollowUp> {
        let points = self.questions.list.follow_ups.iter();
        points.filter(|point| point.done_unix_ms.is_none() && self.lists(&point.repository))
    }

    /// What is over, the last one first.
    fn over(&self) -> Vec<Item> {
        let list = &self.questions.list;
        let questions = list
            .questions
            .iter()
            .filter(|question| question.step.is_over() && self.lists(&question.repository))
            .map(|question| (question.step_unix_ms, Item::Question(question.id)));
        let points = list
            .follow_ups
            .iter()
            .filter(|point| self.lists(&point.repository))
            .filter_map(|point| Some((point.done_unix_ms?, Item::Point(point.id))));
        let mut over: Vec<(u64, Item)> = questions.chain(points).collect();
        over.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
        over.into_iter().map(|(_, item)| item).collect()
    }

    /// The lines of the list, from top to bottom.
    fn items(&self) -> Vec<Item> {
        let questions = self.pending().map(|question| Item::Question(question.id));
        let points = self.to_follow().map(|point| Item::Point(point.id));
        let mut items: Vec<Item> = questions.chain(points).collect();
        if self.questions.unfolded {
            items.extend(self.over());
        }
        items
    }

    /// Whether something can be shown under the list, also when what is over
    /// is folded.
    fn is_there(&self, item: Item) -> bool {
        let repository = match item {
            Item::Question(id) => self.questions.question(id).map(|known| &known.repository),
            Item::Point(id) => self.questions.point(id).map(|known| &known.repository),
        };
        repository.is_some_and(|repository| self.lists(repository))
    }

    /// Brings what is shown in line with the list, and with the project the
    /// window is in.
    pub(super) fn attend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.questions.open {
            return;
        }
        let chosen = self.questions.chosen;
        let chosen = chosen
            .filter(|chosen| self.is_there(*chosen))
            .or_else(|| self.items().first().copied());
        self.questions.chosen = chosen;
        let question = match chosen {
            Some(Item::Question(id)) => self.questions.question(id).cloned(),
            _ => None,
        };
        let reading = self.questions.reading.as_ref();
        let id = question.as_ref().map(|question| question.id);
        if reading.is_some_and(|reading| Some(reading.question) != id) {
            self.questions.reading = None;
        }
        let Some(question) = question else {
            self.questions.shown = None;
            return;
        };
        let shown = self.questions.shown.as_ref();
        if shown.is_some_and(|shown| {
            shown.question == question.id && shown.notes.is_empty() != question.is_open()
        }) {
            return;
        }
        let answers = drafts::of(&self.questions.drafts, &question);
        let inks = box_inks(self.look(window, cx));
        let notes = answers.iter().enumerate().filter(|_| question.is_open());
        let notes = notes
            .map(|(index, answer)| {
                self.note_box(question.id, index, &answer.note, inks, window, cx)
            })
            .collect();
        let queries = question.queries.iter().map(|query| ShownQuery {
            text: prose::inline(&query.text),
            why: prose::parse(&query.why),
            choices: query
                .choices
                .iter()
                .map(|choice| prose::inline(choice))
                .collect(),
        });
        self.questions.shown = Some(Shown {
            question: question.id,
            context: prose::parse(&question.context),
            queries: queries.collect(),
            notes,
        });
    }

    fn note_box(
        &self,
        question: u64,
        index: usize,
        note: &str,
        inks: Inks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Writing {
        let text = cx.new(|cx| TextBox::new(note, "Another answer, or a note", inks, cx));
        let subscription = cx.subscribe_in(&text, window, move |this, text, event, window, cx| {
            match event {
                TextBoxEvent::Changed => {
                    let note = text.read(cx).text().to_owned();
                    this.change_draft(question, index, |answer| answer.note = note);
                }
                TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                    window.focus(&this.questions.focus_handle, cx);
                }
            }
            cx.notify();
        });
        Writing {
            text,
            _subscription: subscription,
        }
    }

    // ------------------------------------------------------ Opening, moving

    /// Shows what waits for the user, on the side: `item`, or what was shown
    /// last. The terminal keeps the keys.
    pub(crate) fn open_questions(
        &mut self,
        item: Option<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side() != Some(Side::Questions) {
            self.leave_side();
        }
        self.in_settings = false;
        self.questions.open = true;
        if let Some(item) = item {
            self.questions.chosen = Some(item);
            // It can be about another project than the place that is shown.
            if !self.is_there(item) {
                self.questions.everywhere = true;
            }
        }
        self.beside.has_keys = self.shown_view().is_none();
        self.show_selection(window, cx);
    }

    pub(crate) fn toggle_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side() == Some(Side::Questions) {
            self.close_side(window, cx);
        } else {
            self.open_questions(None, window, cx);
        }
    }

    /// Shows what the agents of a project ask, from its line in the list.
    pub(super) fn open_questions_of(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut questions = self.questions.list.questions.iter();
        let first = questions.find(|known| known.is_open() && known.repository == repository);
        let first = first.map(|question| Item::Question(question.id));
        self.open_questions(first, window, cx);
    }

    /// Shows what the agent of a session asks, if it does.
    pub(super) fn open_question_of(
        &mut self,
        session: &SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let questions = self.questions.list.questions.iter().rev();
        let mut asked =
            questions.filter(|known| known.is_open() && known.session.as_ref() == Some(session));
        if let Some(id) = asked.next().map(|question| question.id) {
            self.open_questions(Some(Item::Question(id)), window, cx);
        }
    }

    fn choose_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.chosen = Some(item);
        self.attend(window, cx);
        cx.notify();
    }

    fn list_everywhere(&mut self, everywhere: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.everywhere = everywhere;
        self.attend(window, cx);
        cx.notify();
    }

    fn on_questions_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What is typed in a box is for it.
        if !self.questions.focus_handle.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "escape" if self.questions.reading.is_some() => {
                self.questions.reading = None;
                0
            }
            "escape" => {
                self.close_side(window, cx);
                0
            }
            "up" => -1,
            "down" => 1,
            _ => return,
        };
        if step != 0 && self.questions.reading.is_none() {
            let items = self.items();
            let at = items
                .iter()
                .position(|item| Some(*item) == self.questions.chosen);
            let next = match at {
                Some(at) => at.checked_add_signed(step),
                None => Some(0),
            };
            if let Some(item) = next.and_then(|next| items.get(next)) {
                self.choose_item(*item, window, cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Ctrl+Enter sends what is answered, also from the box of a note.
    fn on_questions_key_first(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_it = event.keystroke.key == "enter"
            && event.keystroke.modifiers == gpui::Modifiers::control();
        if !is_it {
            return;
        }
        cx.stop_propagation();
        if let Some(Item::Question(id)) = self.questions.chosen
            && let Some(question) = self.questions.question(id)
            && question.is_open()
            && let Way::Agent(agent) = self.way_to(question)
        {
            let to = agent.id.clone();
            self.send_answer(id, Some(to), window, cx);
        }
    }

    // ----------------------------------------------------------- Answering

    fn change_draft(&mut self, id: u64, index: usize, change: impl FnOnce(&mut QueryAnswer)) {
        let Some(question) = self.questions.question(id) else {
            return;
        };
        let mut answers = drafts::of(&self.questions.drafts, question);
        if let Some(answer) = answers.get_mut(index) {
            change(answer);
        }
        self.questions.drafts.insert(id, answers);
    }

    /// Chooses one of the choices, or none when it was that one.
    fn pick(&mut self, id: u64, index: usize, choice: usize, cx: &mut Context<Self>) {
        self.change_draft(id, index, |answer| {
            answer.choice = (answer.choice != Some(choice)).then_some(choice);
        });
        cx.notify();
    }

    /// What there is to give for a question: what was chosen, or what was
    /// sent already.
    fn answers_of(&self, question: &Question) -> Vec<QueryAnswer> {
        if question.is_open() {
            drafts::of(&self.questions.drafts, question)
        } else {
            question.answers.clone()
        }
    }

    /// Who the answer to a question goes to.
    fn way_to(&self, question: &Question) -> Way<'_> {
        let session = question.to.as_ref().filter(|_| !question.is_open());
        let session = session.or(question.session.as_ref());
        match session.and_then(|session| self.session(session)) {
            Some(session) if self.can_be_told(session) => Way::Agent(session),
            Some(_) => Way::Unable,
            None => Way::Gone,
        }
    }

    /// The other agents of a project that can be given an answer.
    fn others(&self, question: &Question) -> Vec<&SessionInfo> {
        let sessions = self.sessions.iter();
        sessions
            .filter(|known| known.repository == question.repository && self.can_be_told(known))
            .collect()
    }

    /// Sends the answer to a question, once each of its queries has one: to
    /// the agent of a session, or to nobody when the user passes it on.
    pub(super) fn send_answer(
        &mut self,
        id: u64,
        to: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(question) = self.questions.question(id) else {
            return;
        };
        let answers = self.answers_of(question);
        if drafts::answered(&answers) < question.queries.len() {
            return;
        }
        self.tell_daemon(
            Item::Question(id),
            "The answer was not sent",
            move |client| client.answer(id, answers, to),
            window,
            cx,
        );
    }

    /// Copies the answer, for the user to give it where Gypaete cannot.
    fn copy_answer(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.questions.question(id) else {
            return;
        };
        let answered = Question {
            answers: self.answers_of(question),
            ..question.clone()
        };
        let words = format!("{}\n\n{}", answered.title, answered.answers_in_words());
        cx.write_to_clipboard(ClipboardItem::new_string(words));
        self.send_answer(id, None, window, cx);
    }

    pub(super) fn change_question(
        &mut self,
        id: u64,
        change: QuestionChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = match change {
            QuestionChange::TakeBack => "The answer was not taken back",
            QuestionChange::PutAway => "The question is still there",
            QuestionChange::BringBack => "The question was not brought back",
        };
        self.tell_daemon(
            Item::Question(id),
            what,
            move |client| client.change_question(id, change),
            window,
            cx,
        );
    }

    fn tick(&mut self, id: u64, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_daemon(
            Item::Point(id),
            "The point was not changed",
            move |client| client.tick_follow_up(id, done),
            window,
            cx,
        );
    }

    /// Tells the daemon what the user did with a line of the list, away from
    /// the UI thread. It says that the list changed once that is on disk.
    fn tell_daemon(
        &mut self,
        item: Item,
        what: &'static str,
        tell: impl FnOnce(&Client) -> Result<(), ClientError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if !self.questions.sending.insert(item) {
            return;
        }
        let telling = cx.background_spawn(async move { tell(&client) });
        cx.spawn_in(window, async move |this, cx| {
            let told = telling.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.questions.sending.remove(&item);
                if let Err(error) = told {
                    let refusal = Said::Refusal {
                        what: what.to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ----------------------------------------------------------- Following

    /// Opens a box for a point to come back to.
    fn start_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = box_inks(self.look(window, cx));
        let text = cx.new(|cx| TextBox::new("", "What to come back to", inks, cx));
        let subscription =
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                TextBoxEvent::Changed => cx.notify(),
                TextBoxEvent::Done => this.add_point(window, cx),
                TextBoxEvent::Cancelled => {
                    this.questions.adding = None;
                    window.focus(&this.questions.focus_handle, cx);
                    cx.notify();
                }
            });
        window.focus(&text.focus_handle(cx), cx);
        self.questions.adding = Some(Writing {
            text,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Writes down the point that was typed. What is typed stays until the
    /// daemon has it.
    fn add_point(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(adding), Some(client)) = (&self.questions.adding, self.client.clone()) else {
            return;
        };
        let text = adding.text.read(cx).text().trim().to_owned();
        if text.is_empty() {
            self.questions.adding = None;
            window.focus(&self.questions.focus_handle, cx);
            cx.notify();
            return;
        }
        let repository = self.place.repository.clone();
        let typed = text.clone();
        let following = cx.background_spawn(async move { client.follow(None, &repository, &text) });
        cx.spawn_in(window, async move |this, cx| {
            let followed = following.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match followed {
                    Ok(()) => {
                        let adding = this
                            .questions
                            .adding
                            .take_if(|adding| adding.text.read(cx).text().trim() == typed);
                        if let Some(adding) = adding
                            && adding.text.focus_handle(cx).is_focused(window)
                        {
                            window.focus(&this.questions.focus_handle, cx);
                        }
                    }
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: "The point was not written down".to_owned(),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------- Reading

    /// Shows the document that goes with a question, in the place of the
    /// list.
    fn read_document(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(question), Some(client)) = (self.questions.question(id), self.client.clone())
        else {
            return;
        };
        self.questions.reading = Some(Reading {
            question: id,
            name: question.document.clone(),
            text: None,
        });
        let reading = cx.background_spawn(async move {
            let document = client.read_document(id);
            document.map(|Document { text, .. }| prose::parse(&text))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let reading = this.questions.reading.as_mut();
                if let Some(reading) = reading.filter(|reading| reading.question == id) {
                    let with_a_list = |blocks: Vec<Block>| {
                        let list = ListState::new(blocks.len(), ListAlignment::Top, BEYOND);
                        (blocks, list)
                    };
                    reading.text = Some(read.map(with_a_list).map_err(|error| describe(&error)));
                }
                cx.notify();
            });
        })
        .detach();
        window.focus(&self.questions.focus_handle, cx);
        cx.notify();
    }

    /// What the place a question or a point comes from is called.
    fn name_of_origin(&self, repository: &str, worktree: &str) -> String {
        let place = Place::new(repository, worktree);
        let name = places::name(&place, self.worktree(&place));
        if self.questions.everywhere && !repository.is_empty() {
            format!("{repository} › {name}")
        } else {
            name
        }
    }

    #[cfg(test)]
    pub(crate) fn chosen_item(&self) -> Option<Item> {
        self.questions.chosen
    }

    #[cfg(test)]
    pub(crate) fn known_questions(&self) -> &QuestionList {
        &self.questions.list
    }

    #[cfg(test)]
    pub(crate) fn draft_of(&self, id: u64) -> Option<&Vec<QueryAnswer>> {
        self.questions.drafts.get(&id)
    }

    /// Whether what goes with a question is there to be read.
    #[cfg(test)]
    pub(crate) fn is_document_read(&self) -> bool {
        let reading = self.questions.reading.as_ref();
        reading.is_some_and(|reading| matches!(reading.text, Some(Ok(_))))
    }
}

fn box_inks(look: Look) -> Inks {
    let colors = look.colors;
    Inks {
        text: colors.text,
        hint: colors.dim,
        cursor: colors.accent,
        selection: colors.accent.opacity(0.25),
    }
}

/// What is said of a question that was answered, or put away.
fn step_in_words(step: &QuestionStep) -> String {
    match step {
        QuestionStep::Unknown => "Update Gypaete to see what became of it.".to_owned(),
        QuestionStep::Open => String::new(),
        QuestionStep::Held(why) if why.is_empty() => "Sent.".to_owned(),
        QuestionStep::Held(why) => format!("Not given yet: {why}."),
        QuestionStep::Written => {
            "In the terminal of its agent, which has not started on it.".to_owned()
        }
        QuestionStep::Taken => "Its agent has the answer.".to_owned(),
        QuestionStep::InTerminal(_) => "Answered in the terminal.".to_owned(),
        QuestionStep::ByHand => "You passed the answer on.".to_owned(),
        QuestionStep::PutAway => "Put away without an answer.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_ago_something_was_is_said_shortly() {
        let minute = 60_000;
        for (then, words) in [
            (0, "now"),
            (59_999, "now"),
            (12 * minute, "12 min"),
            (60 * minute, "1 h"),
            (24 * 60 * minute - 1, "23 h"),
            (24 * 60 * minute, "1 day"),
            (4 * 24 * 60 * minute, "4 days"),
        ] {
            assert_eq!(age(minute, minute + then), words);
        }
        // The clock was set back since.
        assert_eq!(age(minute, 0), "now");
    }

    #[test]
    fn what_is_left_open_is_said_before_its_agent_goes() {
        assert_eq!(left_open(0), "");
        assert!(left_open(1).contains("asks you something"));
        assert!(left_open(3).contains("asks you 3 things"));
    }

    #[test]
    fn why_an_answer_is_not_given_yet_is_said() {
        let held = QuestionStep::Held("its agent is at work".to_owned());
        assert_eq!(step_in_words(&held), "Not given yet: its agent is at work.");
        assert_eq!(step_in_words(&QuestionStep::Held(String::new())), "Sent.");
    }
}
