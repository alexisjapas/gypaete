//! What waits for the user (ADR 0043): what agents ask them, and the points
//! they follow. The daemon keeps all of it. A question is shown beside the
//! terminal of the agent that asks it, and all of it under the pill at the top
//! of the list (ADR 0046). The window keeps what was chosen and not sent.

mod view;

pub(super) use view::{HEADER_HEIGHT, TEXT_WIDTH};

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyDownEvent,
    ListAlignment, ListState, Pixels, SharedString, Subscription, Window, div, prelude::*,
};
use gypaete_client::{
    self as client, ClientError, Document, FollowUp, QueryAnswer, Question, QuestionChange,
    QuestionList, QuestionStep, SessionId, SessionInfo,
};

use super::beside::{Extent, Side};
use super::look::{Look, Tip};
use super::{Said, Workspace};
use crate::computers::{self, Daemons};
use crate::drafts::{self, Drafts};
use crate::drawn::Named as _;
use crate::places::{self, Place};
use crate::prose::{self, Block, Words};
use crate::status::Mark;
use crate::text_box::{Inks, TextBox, TextBoxEvent};
use crate::zoom::px;
use crate::{describe, status, zoom};

/// How far beyond the page the blocks of a document are laid out.
const BEYOND: Pixels = gpui::px(800.);

/// One line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Item {
    Question(u64),
    Point(u64),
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
    /// The zoom the blocks of the text were measured with.
    zoom: zoom::Measured,
}

pub(super) struct Questions {
    /// What waits on every computer: this one first.
    pub(super) list: QuestionList,
    /// What the daemon of this computer last listed.
    here: QuestionList,
    /// The daemon of this computer gave its list.
    here_listed: bool,
    /// The computers whose lists were taken in, `None` being this one: what
    /// is new there from then on is news.
    known: HashSet<Option<String>>,
    /// Why it could not be had the last time.
    refused: Option<String>,
    /// It is being asked for, and is to be again: it changed since.
    listing: bool,
    listing_again: bool,
    /// The question the panel shows, beside the terminal (ADR 0046).
    pub(super) panel: Option<u64>,
    /// One the user asked for: from the list of all that waits, with the
    /// gold button, or as the next one of its agent. It is shown whatever
    /// else is on the side.
    picked: Option<u64>,
    /// The session whose panel the user closed, while they stay on it.
    dismissed: Option<SessionId>,
    /// The question on the screen that its agent took back while the user
    /// was answering it: a line says so, under the tabs (ADR 0054).
    pub(super) gone: Option<u64>,
    /// The session that was looked at the last time the panel was seen to.
    seen: Option<SessionId>,
    /// The list of all that waits is unfolded, under the pill.
    pub(super) overview: bool,
    /// Where the pill was last drawn: the list is under it, and a click on
    /// it is not one outside the list.
    pub(super) pill: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// What is over is listed too.
    unfolded: bool,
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
            here: QuestionList::default(),
            here_listed: false,
            known: HashSet::new(),
            refused: None,
            listing: false,
            listing_again: false,
            panel: None,
            picked: None,
            dismissed: None,
            gone: None,
            seen: None,
            overview: false,
            pill: Rc::default(),
            unfolded: false,
            shown: None,
            drafts,
            sending: HashSet::new(),
            adding: None,
            reading: None,
            focus_handle: cx.focus_handle(),
            last_focus: None,
        }
    }

    /// Lets go of the question the user asked for: the side is left to the
    /// terminals.
    pub(super) fn picked_away(&mut self) {
        self.picked = None;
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

pub(super) fn now_unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

/// How long ago something was, as short as it can be said.
pub(super) fn age(then: u64, now: u64) -> String {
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
        1 => "It asks you something that you have not answered: it waits for you all the same. "
            .to_owned(),
        _ => format!(
            "It asks you {count} things that you have not answered: they wait for you all the same. "
        ),
    }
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
                    Ok(list) => {
                        this.questions.here = list;
                        this.questions.here_listed = true;
                        this.gather_questions(window, cx);
                    }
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

    /// Takes in what waits on every computer, this one first.
    pub(super) fn gather_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut list = self.questions.here.clone();
        for other in &self.others.computers {
            let theirs = other.questions.clone();
            list.questions.extend(theirs.questions);
            list.follow_ups.extend(theirs.follow_ups);
            list.sheets.extend(theirs.sheets);
            list.decided.extend(theirs.decided);
        }
        self.take_questions(list, window, cx);
        self.note_who_has_what_was_found();
        self.read_what_was_let_go(window, cx);
    }

    fn take_questions(&mut self, list: QuestionList, window: &mut Window, cx: &mut Context<Self>) {
        let reached = self.others.computers.iter().filter(|other| other.reached);
        let listed = reached
            .filter_map(|other| other.computer.name())
            .map(|name| Some(name.to_owned()))
            .chain(self.questions.here_listed.then_some(None))
            .collect();
        let questions = &mut self.questions;
        questions.refused = None;
        let known = std::mem::replace(&mut questions.known, listed);
        let before = std::mem::replace(&mut questions.list, list);
        drafts::settle(&mut questions.drafts, &questions.list);
        let is_new =
            |question: &&Question| !before.questions.iter().any(|known| known.id == question.id);
        let news: Vec<Question> = questions
            .list
            .questions
            .iter()
            .filter(|question| question.is_open())
            .filter(|question| {
                known.contains(&computers::computer_of(&question.repository).map(str::to_owned))
            })
            .filter(is_new)
            .cloned()
            .collect();
        if let Some(picked) = questions.picked {
            let was = before.questions.iter().find(|known| known.id == picked);
            let now = questions.question(picked);
            // What the user asked for is over: it goes, as one that opened
            // by itself does. One that was over already stays, to be read.
            if let (Some(was), Some(now)) = (was, now)
                && !was.step.is_over()
                && now.step.is_over()
            {
                questions.picked = None;
            }
        }
        // What its agent no longer asks, on the screen (ADR 0054): the panel
        // goes to what replaces it, or to what comes next, and a line says
        // what went if the user had begun to answer.
        if let Some(shown) = questions.panel
            && before
                .questions
                .iter()
                .any(|known| known.id == shown && !known.step.is_over())
        {
            match questions.question(shown).map(|now| &now.step) {
                Some(QuestionStep::Replaced(by)) => questions.picked = Some(*by),
                Some(QuestionStep::Withdrawn(_)) => {
                    let draft = questions.drafts.get(&shown);
                    if draft.is_some_and(|draft| drafts::answered(draft) > 0) {
                        questions.gone = Some(shown);
                    }
                }
                _ => {}
            }
        }
        for question in &news {
            self.tell_of_question(question, window, cx);
        }
        self.hold_what_asks(&news, cx);
        let shown = self.questions.panel;
        self.attend(window, cx);
        // The keys go back to the terminal when the panel goes.
        if self.questions.panel != shown {
            self.show_selection(window, cx);
        }
    }

    /// An agent asks something: its panel opens if it is the one that is
    /// looked at, and the user is told through the system when they do not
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
        // Something new opens it again, though it was closed, and over
        // a sheet the user opened.
        if self.selected() == Some(session) {
            self.questions.dismissed = None;
            self.sheets.give_way();
        }
        if self.shows_questions_of(window).contains(session) {
            return;
        }
        if let Some(info) = self.session(session) {
            let place = Place::of(info);
            self.tell_of_session(client::asks(info, question), &place, cx);
        }
    }

    /// The sessions whose questions the user has before them as they are
    /// asked: the one that is looked at, whose question is beside its
    /// terminal or behind its gold button, and all of them while the list of
    /// what waits is unfolded.
    pub(crate) fn shows_questions_of(&self, window: &Window) -> Vec<SessionId> {
        if !window.is_window_active() {
            return Vec::new();
        }
        if self.questions.overview {
            let sessions = self.sessions.iter();
            return sessions.map(|known| known.id.clone()).collect();
        }
        let is_asking = self.prompt.is_some()
            || self.naming.is_some()
            || self.renaming.is_some()
            || self.said.is_some()
            || self.menu.is_some();
        if is_asking || self.in_page() {
            return Vec::new();
        }
        self.selected().into_iter().cloned().collect()
    }

    // ----------------------------------------------------- What is listed

    /// How many questions of a project wait for an answer.
    pub(super) fn asked_in(&self, repository: &str) -> usize {
        let shown = self.others.shown_as(repository);
        self.open_questions_where(|question| self.others.shown_as(&question.repository) == shown)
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

    /// The questions of a place whose agent has not had its answer, the
    /// oldest first: those that wait for the user, and those whose answer is
    /// on its way.
    pub(super) fn unanswered_in(&self, place: &Place) -> Vec<&Question> {
        self.pending()
            .filter(|question| {
                question.repository == place.repository && question.worktree == place.worktree
            })
            .collect()
    }

    /// Why a worktree that is ready does not go by itself: its agent asked
    /// something, and has not had the answer.
    pub(super) fn waits_for_an_answer(&self, place: &Place) -> Option<&'static str> {
        let unanswered = self.unanswered_in(place);
        if unanswered.iter().any(|question| question.is_open()) {
            Some("it waits for your answer")
        } else {
            (!unanswered.is_empty()).then_some("your answer is on its way")
        }
    }

    /// What is said first when worktrees are about to be merged while the
    /// agents there have not had an answer, with the question that a click
    /// leads to. Nothing when they had them all.
    pub(super) fn merged_without_answer(&self, places: &[Place]) -> Option<(u64, String)> {
        let asking: Vec<(&Place, Vec<&Question>)> = places
            .iter()
            .map(|place| (place, self.unanswered_in(place)))
            .filter(|(_, questions)| !questions.is_empty())
            .collect();
        let all = || asking.iter().flat_map(|(_, questions)| questions);
        let open = all().find(|question| question.is_open());
        let first = open.or_else(|| all().next())?;
        let name = |place: &Place| places::name(place, self.worktree(place));
        let words = match &asking[..] {
            [(place, questions)] => {
                let who = if places.len() == 1 {
                    "Its agent".to_owned()
                } else {
                    format!("The agent of {}", name(place))
                };
                match (open.is_some(), questions.len()) {
                    (true, 1) => format!(
                        "{who} waits for your answer, and it would be merged without it: {}",
                        first.title
                    ),
                    (true, count) => format!(
                        "{who} waits for your answer to {count} questions, and it would be \
                         merged without them. The first: {}",
                        first.title
                    ),
                    (false, _) => format!(
                        "{who} has not had your answer yet, and it would be merged without \
                         what it changes: {}",
                        first.title
                    ),
                }
            }
            several => {
                let names: Vec<String> = several.iter().map(|(place, _)| name(place)).collect();
                format!(
                    "{} of them wait for your answer, and would be merged without it: {}",
                    several.len(),
                    names.join(", ")
                )
            }
        };
        Some((first.id, words))
    }

    /// That, in gold, above the rest of what is asked. A click leaves the
    /// merge for the question.
    pub(super) fn without_answer_shown(
        &self,
        places: &[Place],
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (id, words) = self.merged_without_answer(places)?;
        let colors = look.colors;
        Some(
            div()
                .id("without-answer")
                .named(&self.drawn, || "without-answer".to_owned())
                .relative()
                .flex()
                .items_start()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(5.))
                .bg(colors.wash)
                .border_1()
                .border_color(colors.wash_line)
                .text_color(colors.gold_text)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.gold))
                .tooltip(Tip::of("Show the question".to_owned(), look))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.dismiss(window, cx);
                    this.go_to_question(id, window, cx);
                }))
                .child(div().flex_shrink_0().pt(px(1.)).child(self.mark(
                    Mark::Waiting,
                    colors.gold,
                    look,
                )))
                .child(div().flex_1().min_w_0().child(SharedString::from(words))),
        )
    }

    /// How many wait for the user: the agents that cannot go on, and the
    /// others that ask, once for each. A question whose session was closed
    /// waits all the same.
    pub(super) fn how_many_wait(&self) -> usize {
        let mut waiting: Vec<Option<&SessionId>> =
            self.blocked().map(|session| Some(&session.id)).collect();
        let questions = self.questions.list.questions.iter();
        for question in questions.filter(|question| question.is_open()) {
            // As the icon counts them: those whose session is gone, once.
            let session = question.session.as_ref();
            if !waiting.contains(&session) {
                waiting.push(session);
            }
        }
        waiting.len()
    }

    /// The agents that cannot go on, and ask nothing: what the list of all
    /// that waits has above the questions.
    pub(super) fn blocked(&self) -> impl Iterator<Item = &SessionInfo> {
        let sessions = self.sessions.iter();
        sessions.filter(|session| status::mark(session) == Mark::Waiting)
    }

    pub(super) fn open_questions_where(&self, is_it: impl Fn(&Question) -> bool) -> usize {
        let questions = self.questions.list.questions.iter();
        questions
            .filter(|question| question.is_open() && is_it(question))
            .count()
    }

    /// The questions that are not over, in the order they were asked.
    pub(super) fn pending(&self) -> impl Iterator<Item = &Question> {
        let questions = self.questions.list.questions.iter();
        questions.filter(|question| !question.step.is_over())
    }

    /// The points that are still followed.
    pub(super) fn to_follow(&self) -> impl Iterator<Item = &FollowUp> {
        let points = self.questions.list.follow_ups.iter();
        points.filter(|point| point.done_unix_ms.is_none())
    }

    /// What is over, the last one first.
    fn over(&self) -> Vec<Item> {
        let list = &self.questions.list;
        let questions = list
            .questions
            .iter()
            .filter(|question| question.step.is_over())
            .map(|question| (question.step_unix_ms, Item::Question(question.id)));
        let points = list
            .follow_ups
            .iter()
            .filter_map(|point| Some((point.done_unix_ms?, Item::Point(point.id))));
        let mut over: Vec<(u64, Item)> = questions.chain(points).collect();
        over.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
        over.into_iter().map(|(_, item)| item).collect()
    }

    // ------------------------------------------------------ What is shown

    /// The questions of a session that are not over, the oldest first: those
    /// its panel shows, one at a time.
    fn to_show_of<'a>(&'a self, session: &'a SessionId) -> impl Iterator<Item = &'a Question> {
        let questions = self.pending();
        questions.filter(move |question| question.session.as_ref() == Some(session))
    }

    /// The question the panel shows, as things are: the one the user asked
    /// for, or else the first of the agent that is looked at. That one is
    /// not shown over the changes, where the terminal would be covered for
    /// it, nor once the user closed it while they stay there.
    fn question_to_show(&self) -> Option<u64> {
        let questions = &self.questions;
        if let Some(picked) = questions
            .picked
            .filter(|id| questions.question(*id).is_some())
        {
            return Some(picked);
        }
        // The user opened a sheet: what its agent asks waits behind its
        // button.
        if self.sheets.is_picked() {
            return None;
        }
        let session = self.selected()?;
        let is_away = questions.dismissed.as_ref() == Some(session)
            || self.in_page()
            || self.changes_are_open()
            || self.beside.extent() == Extent::Alone;
        if is_away {
            return None;
        }
        self.to_show_of(session).next().map(|question| question.id)
    }

    /// The question of the agent that is looked at that waits behind its
    /// gold button: it asks, and the panel shows none of its questions.
    pub(super) fn question_behind(&self) -> Option<u64> {
        let session = self.selected()?;
        let shown = self
            .questions
            .panel
            .and_then(|id| self.questions.question(id));
        if shown.is_some_and(|shown| shown.session.as_ref() == Some(session)) {
            return None;
        }
        let mut asked = self
            .to_show_of(session)
            .filter(|question| question.is_open());
        asked.next().map(|question| question.id)
    }

    /// Brings what is shown in line with what is looked at and with the
    /// list: the question of the panel, laid out, or else the sheet.
    pub(super) fn attend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.sheet_shown();
        self.follow_sheets();
        self.attend_questions(window, cx);
        self.attend_sheet(sheet, window, cx);
    }

    fn attend_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another session is looked at: what was closed or asked for there
        // is not for this one.
        let looked_at = self.selected().cloned();
        if looked_at != self.questions.seen {
            self.questions.seen = looked_at;
            self.questions.dismissed = None;
            self.questions.picked = None;
            self.questions.gone = None;
        }
        let before = self.questions.panel;
        let id = self.question_to_show();
        self.questions.panel = id;
        if id != before {
            // The terminal keeps the keys, when there is one beside it.
            self.beside.has_keys = id.is_some() && self.shown_view().is_none();
        }
        let reading = self.questions.reading.as_ref();
        if reading.is_some_and(|reading| Some(reading.question) != id) {
            self.questions.reading = None;
        }
        let question = id.and_then(|id| self.questions.question(id));
        let Some(question) = question.cloned() else {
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

    /// Shows a question in the panel, whatever else is on the side. The
    /// terminal keeps the keys.
    pub(crate) fn show_question(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_pages();
        self.questions.overview = false;
        self.questions.picked = Some(id);
        self.sheets.give_way();
        self.questions.dismissed = None;
        self.show_selection(window, cx);
    }

    /// Closes the panel. It does not answer: the gold button stays, and the
    /// panel is there again the next time the user comes to that agent, or
    /// when it asks something new.
    pub(super) fn dismiss_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.picked = None;
        self.questions.dismissed = self.selected().cloned();
        self.beside.reset();
        self.show_selection(window, cx);
    }

    /// Ctrl+Shift+Q: the question of the agent that is looked at, shown or
    /// hidden, or else the list of all that waits.
    pub(crate) fn toggle_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side() == Some(Side::Questions) {
            self.dismiss_question(window, cx);
        } else if let Some(id) = self.question_behind() {
            self.show_question(id, window, cx);
        } else {
            self.toggle_overview(window, cx);
        }
    }

    /// Unfolds the list of all that waits under the pill, or folds it.
    pub(super) fn toggle_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.overview = !self.questions.overview;
        self.questions.adding = None;
        self.show_selection(window, cx);
    }

    pub(super) fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.questions.overview {
            self.toggle_overview(window, cx);
        }
    }

    pub(super) fn fold_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.questions.overview {
            self.toggle_overview(window, cx);
        }
    }

    /// Goes to a question of the list: to its agent, beside which it opens,
    /// or, without one, beside what is shown.
    pub(super) fn go_to_question(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let session = self
            .questions
            .question(id)
            .and_then(|known| known.session.clone());
        if let Some(session) = session.filter(|session| self.session(session).is_some()) {
            self.select(session, window, cx);
        }
        self.show_question(id, window, cx);
    }

    /// Goes to an agent that waits.
    fn go_to_session(&mut self, session: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.overview = false;
        self.select(session, window, cx);
    }

    /// Shows what the agent of a session asks, if it does: the last of it.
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
            self.show_question(id, window, cx);
        }
    }

    /// Shows the question of the same agent before or after the one in the
    /// panel.
    fn step_question(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self
            .questions
            .panel
            .and_then(|id| self.questions.question(id))
        else {
            return;
        };
        let Some(session) = shown.session.clone() else {
            return;
        };
        let ids: Vec<u64> = self
            .to_show_of(&session)
            .map(|question| question.id)
            .collect();
        let at = ids.iter().position(|id| Some(*id) == self.questions.panel);
        let next = at.and_then(|at| at.checked_add_signed(step));
        if let Some(id) = next.and_then(|next| ids.get(next)) {
            self.show_question(*id, window, cx);
        }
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
        match event.keystroke.key.as_str() {
            "escape" if self.questions.reading.is_some() => self.questions.reading = None,
            "escape" => self.dismiss_question(window, cx),
            _ => return,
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
        if let Some(id) = self.questions.panel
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
        if drafts::keeps_its_draft(question) {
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
            move |daemons| daemons.answer(id, answers, to),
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
            move |daemons| daemons.change_question(id, change),
            window,
            cx,
        );
    }

    fn tick(&mut self, id: u64, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_daemon(
            Item::Point(id),
            "The point was not changed",
            move |daemons| daemons.tick_follow_up(id, done),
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
        tell: impl FnOnce(&Daemons) -> Result<(), ClientError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        if !self.questions.sending.insert(item) {
            return;
        }
        let telling = cx.background_spawn(async move { tell(&daemons) });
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
                    this.show_selection(window, cx);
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
        let Some(adding) = &self.questions.adding else {
            return;
        };
        let daemons = self.daemons();
        let text = adding.text.read(cx).text().trim().to_owned();
        if text.is_empty() {
            self.questions.adding = None;
            self.show_selection(window, cx);
            return;
        }
        let repository = self.place.repository.clone();
        let typed = text.clone();
        let following =
            cx.background_spawn(async move { daemons.follow(None, &repository, &text) });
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
                            this.show_selection(window, cx);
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
        let Some(question) = self.questions.question(id) else {
            return;
        };
        let daemons = self.daemons();
        self.questions.reading = Some(Reading {
            question: id,
            name: question.document.clone(),
            text: None,
            zoom: zoom::Measured::default(),
        });
        let reading = cx.background_spawn(async move {
            let document = daemons.read_document(id);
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

    /// What the place a question or a point comes from is called: with its
    /// project, in the list of all that waits.
    pub(super) fn name_of_origin(
        &self,
        repository: &str,
        worktree: &str,
        with_project: bool,
    ) -> String {
        let place = Place::new(repository, worktree);
        let name = places::name(&place, self.worktree(&place));
        if with_project && !repository.is_empty() {
            format!("{repository} › {name}")
        } else {
            name
        }
    }

    /// Whether the list of all that waits is unfolded.
    #[cfg(test)]
    pub(crate) fn is_overview_open(&self) -> bool {
        self.questions.overview
    }

    /// The question the panel shows, if it is there.
    #[cfg(test)]
    pub(crate) fn question_shown(&self) -> Option<u64> {
        self.questions
            .panel
            .filter(|_| self.side() == Some(Side::Questions))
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

pub(super) fn box_inks(look: Look) -> Inks {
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
        QuestionStep::Withdrawn(why) => format!("Taken back by its agent: {why}"),
        QuestionStep::Replaced(by) => {
            format!("Replaced by question {by}, which its agent asked instead.")
        }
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
