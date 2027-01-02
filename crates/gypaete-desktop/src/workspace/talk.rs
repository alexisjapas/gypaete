//! The conversation of an agent that runs without its terminal (ADR 0072),
//! in the place of its terminal: what was said and done, what it waits for,
//! and the box the user writes in.
//!
//! The conversation is in the client library, which is told what is new in
//! it. Here is what the user has of it on the screen: what they unfolded,
//! what they are writing and what they are choosing.

mod rows;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, ListAlignment, ListState, PathPromptOptions, Pixels,
    SharedString, Subscription, Task, Window,
};
use gypaete_client::{
    AgentChoice, AgentCommand, AgentRequest, ChosenAnswer, ClientError, ConversationAbilities,
    ConversationState, RemoteTerminal, RequestAnswer, RequestKind, SaidPicture, Say, Talker,
};

use self::rows::Row;
use super::look::Look;
use super::questions::{box_inks, now_unix_ms};
use crate::describe;
use crate::drawn::Drawn;
use crate::prose::Selectable;
use crate::status::Mark;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::zoom;

/// How far beyond the screen rows are prepared.
const BEYOND: Pixels = gpui::px(800.);
/// The time of what goes on is said by the second.
const SECOND: Duration = Duration::from_secs(1);
/// How often what is new is taken from another computer, at most.
const FROM_ELSEWHERE: Duration = Duration::from_millis(200);
/// What a picture can have at most: what the agents take of one.
const PICTURE_LIMIT: usize = 3_750_000;
/// The pictures the agents take, by the ending of their names.
const PICTURES: [(&str, &str); 5] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];
/// How many commands are listed at once.
const COMMANDS_SHOWN: usize = 8;

/// What the page tells whoever holds it.
#[derive(Clone, Debug)]
pub(crate) enum TalkEvent {
    /// The user wants to see what changed where the agent works.
    ShowChanges,
    /// The agent did something to the topics of its project, at this time.
    TopicsTouched(u64),
    /// The user wants to dictate in the box, or is done.
    Dictate(Entity<TextBox>),
    /// What was heard was not what the user sent: they corrected it.
    Corrected { heard: String, sent: String },
}

/// What is drawn between the conversation and its box, by whoever shows it.
pub(crate) type Above = Rc<dyn Fn(&mut Window, &mut App) -> Option<AnyElement>>;

/// What the user chooses above the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choosing {
    Model,
    Mode,
}

/// A picture that goes with what is written.
struct Picture {
    name: String,
    said: SaidPicture,
}

/// All of what a step gave, once it was asked for.
enum Output {
    Reading,
    Read { text: String, cut: bool },
}

/// All of what the agent asks to do, once the user wants to see more than
/// how it starts.
enum Whole {
    Reading,
    Read {
        /// Line by line: only those that are seen are laid out.
        rows: Rc<[rows::Asked]>,
        list: ListState,
        zoom: zoom::Measured,
        /// How many lines are still not there.
        left: u64,
    },
}

pub(crate) struct TalkView {
    terminal: Rc<RemoteTerminal>,
    /// What its agent is called, and whether it runs on another computer.
    agent: String,
    elsewhere: bool,
    /// Whether it works in a repository, whose changes can be shown.
    has_changes: bool,
    /// Something is new since the last frame. It is only taken, and what
    /// comes after it asked for, when the page is drawn.
    stale: bool,
    /// When it was last taken, and what takes it next when that is not yet.
    taken: Instant,
    soon: Option<Task<()>>,
    known: bool,
    state: ConversationState,
    abilities: ConversationAbilities,
    rows: Vec<Row>,
    /// The last step that did something to the topics, among those that were
    /// seen.
    touched: Option<u64>,
    /// Only its box is drawn, on one line: whoever shows it says the rest.
    in_a_line: bool,
    /// It is beside the page of its project: Escape goes back to that page.
    on_a_page: bool,
    above: Option<Above>,
    list: ListState,
    zoom: zoom::Measured,
    /// What was folded or unfolded by hand, by the first of the steps.
    folds: HashMap<u64, bool>,
    /// The steps of which what they gave is shown.
    opened: HashSet<u64>,
    outputs: HashMap<u64, Output>,
    /// What the user selected something in last.
    selected: Option<Selectable>,
    text: Entity<TextBox>,
    _written: Subscription,
    pictures: Vec<Picture>,
    /// What is chosen for the questions of a request, by its identifier.
    answers: (String, Vec<ChosenAnswer>),
    /// The same, for all of what it is about.
    whole: Option<(String, Whole)>,
    /// How high what it is about is at most: the buttons and the box are
    /// under it, in the smallest window too.
    asked_height: Pixels,
    choosing: Option<Choosing>,
    /// Which of the commands that are listed Enter takes. `None` once the
    /// list was put away, until something else is written.
    command: Option<usize>,
    /// What could not be done last, and why.
    problem: Option<String>,
    /// What was said before is being read.
    reading_older: bool,
    ticking: Option<Task<()>>,
    opened_at: Instant,
    font_family: SharedString,
    /// Where the parts of the window were drawn.
    drawn: Drawn,
}

impl EventEmitter<TalkEvent> for TalkView {}

impl Focusable for TalkView {
    /// Whatever is typed is for the box.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl TalkView {
    /// The page of the session of a terminal, and whether that is on another
    /// computer. `written` is what was typed before there was a box for it.
    pub(crate) fn new(
        (terminal, elsewhere): (Rc<RemoteTerminal>, bool),
        written: &str,
        font_family: SharedString,
        drawn: Drawn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inks = box_inks(Look::of(window, 0., cx));
        let text = cx.new(|cx| TextBox::new(written, "", inks, cx));
        let subscription = cx.subscribe_in(&text, window, |this, _, event, _, cx| match event {
            TextBoxEvent::Changed => {
                this.command = Some(0);
                this.choosing = None;
                cx.notify();
            }
            TextBoxEvent::Done => this.send(cx),
            TextBoxEvent::Cancelled => this.stop(cx),
        });
        let agent = match terminal.info().agent.as_str() {
            "claude" => "Claude".to_owned(),
            other => other.to_owned(),
        };
        Self {
            has_changes: !terminal.info().repository.is_empty(),
            terminal,
            agent,
            elsewhere,
            stale: true,
            taken: Instant::now(),
            soon: None,
            known: false,
            state: ConversationState::default(),
            abilities: ConversationAbilities::default(),
            rows: Vec::new(),
            touched: None,
            in_a_line: false,
            on_a_page: false,
            above: None,
            list: ListState::new(0, ListAlignment::Bottom, BEYOND),
            zoom: zoom::Measured::default(),
            folds: HashMap::new(),
            opened: HashSet::new(),
            outputs: HashMap::new(),
            selected: None,
            text,
            _written: subscription,
            pictures: Vec::new(),
            answers: Default::default(),
            whole: None,
            asked_height: Pixels::ZERO,
            choosing: None,
            command: Some(0),
            problem: None,
            reading_older: false,
            ticking: None,
            opened_at: cx.background_executor().now(),
            font_family,
            drawn,
        }
    }

    /// Goes on with the same conversation over another connection.
    pub(crate) fn reconnect(&mut self, terminal: Rc<RemoteTerminal>, cx: &mut Context<Self>) {
        self.terminal = terminal;
        self.news(cx);
    }

    /// Something new came in the conversation. From another computer it is
    /// taken at once after a rest, and then a few times a second at most:
    /// a text that is being written comes in pieces of some words, and what
    /// each of them costs the network is mostly its journey
    /// (docs/performance.md).
    pub(crate) fn heard(&mut self, cx: &mut Context<Self>) {
        let wait = FROM_ELSEWHERE.saturating_sub(self.taken.elapsed());
        if !self.elsewhere || wait.is_zero() {
            self.news(cx);
        } else if self.soon.is_none() {
            let timer = cx.background_executor().timer(wait);
            self.soon = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.soon = None;
                    this.news(cx);
                });
            }));
        }
    }

    /// The page is no longer what there is to show.
    fn news(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        cx.notify();
    }

    /// Takes what is new, which has what comes after it asked for.
    fn take_news(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        self.taken = Instant::now();
        let (folds, before) = (&self.folds, &self.rows);
        let (state, abilities) = (&mut self.state, &mut self.abilities);
        let (known, rows) = self.terminal.conversation(|conversation| {
            state.clone_from(conversation.state());
            if abilities != conversation.abilities() {
                abilities.clone_from(conversation.abilities());
            }
            let rows = rows::rows(conversation, folds, before);
            (conversation.is_known(), rows)
        });
        if let Some((step, ended)) = rows::last_on_topics(&rows)
            && self.touched < Some(step)
        {
            self.touched = Some(step);
            cx.emit(TalkEvent::TopicsTouched(ended));
        }
        self.known = known;
        if let Some((replaced, by)) = rows::replaced(&self.rows, &rows) {
            if replaced.len() == by {
                self.list.remeasure_items(replaced);
            } else {
                self.list.splice(replaced, by);
            }
        }
        self.rows = rows;
        if let Some(request) = self.state.requests.first()
            && self.answers.0 != request.id
        {
            let questions = match &request.what {
                RequestKind::Questions(questions) => questions.len(),
                _ => 0,
            };
            self.answers = (request.id.clone(), vec![ChosenAnswer::default(); questions]);
        }
    }

    /// How it is drawn in this frame: whole, or its box alone on one line.
    /// Whoever draws it says so, as it can be drawn elsewhere in the next one.
    pub(crate) fn draw_in_a_line(&mut self, in_a_line: bool) {
        self.in_a_line = in_a_line;
    }

    /// Whether it is on the page of its project in this frame, or in its tab.
    pub(crate) fn draw_on_a_page(&mut self, on_a_page: bool) {
        self.on_a_page = on_a_page;
    }

    /// What is drawn over its box, where there is something to.
    pub(crate) fn put_above(&mut self, above: Above) {
        self.above = Some(above);
    }

    /// Where the conversation is, in one line: what its agent last said, or
    /// what it waits for.
    pub(crate) fn now_in_a_line(&mut self, cx: &mut Context<Self>) -> (Mark, String) {
        self.take_news(cx);
        let said = rows::last_words(&self.rows);
        let works = self.state.turn_unix_ms != 0;
        if !self.state.over.is_empty() {
            (Mark::Failed, self.state.over.clone())
        } else if !self.state.requests.is_empty() {
            (Mark::Waiting, "It waits for your answer".to_owned())
        } else if works || !self.known || !self.state.ready {
            let words = if works { "Working" } else { "Starting" };
            (Mark::Working, said.unwrap_or_else(|| words.to_owned()))
        } else {
            let nothing = || "Nothing was said yet".to_owned();
            (Mark::Over, said.unwrap_or_else(nothing))
        }
    }

    /// Whether a list is open, which Escape puts away before anything else.
    pub(crate) fn has_a_list_open(&self, cx: &App) -> bool {
        self.choosing.is_some() || !self.listed(cx).is_empty()
    }

    /// Lays out again the row a step is in.
    fn remeasure(&self, id: u64) {
        let has = |row: &Row| match row {
            Row::Block(shown) => match &shown.block {
                gypaete_client::Block::Steps(steps) => steps.0.iter().any(|one| one.entry.id == id),
                gypaete_client::Block::Entry(entry) => entry.id == id,
            },
            _ => false,
        };
        if let Some(at) = self.rows.iter().position(has) {
            self.list.remeasure_items(at..at + 1);
        }
    }

    /// What goes on is said with the time it took so far: once a second,
    /// while it is on the screen.
    fn keep_counting(&mut self, cx: &mut Context<Self>) {
        let goes_on = self.state.turn_unix_ms != 0 || !self.state.background.is_empty();
        if !goes_on || self.ticking.is_some() {
            return;
        }
        let second = cx.background_executor().timer(SECOND);
        self.ticking = Some(cx.spawn(async move |this, cx| {
            second.await;
            let _ = this.update(cx, |this, cx| {
                this.ticking = None;
                cx.notify();
            });
        }));
    }

    // ------------------------------------------------------------- Speaking

    /// Asks something of the agent, away from the UI thread. `what` is what
    /// is said of it if it cannot be done.
    fn ask_for(
        &mut self,
        what: &'static str,
        asks: impl FnOnce(&Talker) -> Result<(), ClientError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.problem = None;
        let talker = self.terminal.talker();
        let asking = cx.background_spawn(async move { asks(&talker) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = asking.await {
                let _ = this.update(cx, |this, cx| this.refused(what, &error, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn refused(&mut self, what: &str, error: &ClientError, cx: &mut Context<Self>) {
        self.problem = Some(format!("{what}: {}", describe(error)));
        cx.notify();
    }

    /// Whether what is written is for the agent now: something is, and its
    /// program is there.
    fn can_send(&self, cx: &App) -> bool {
        let written = !self.text.read(cx).text().trim().is_empty();
        self.state.over.is_empty() && (written || !self.pictures.is_empty())
    }

    /// What is written goes to the agent: as what the user says, or as why
    /// they refuse what it asks.
    fn send(&mut self, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let text = self.text.read(cx).text().trim().to_owned();
        let request = self.state.requests.first().cloned();
        let heard = self.text.update(cx, TextBox::take_heard);
        if let Some(heard) = heard.corrected_in(&text) {
            let sent = text.clone();
            cx.emit(TalkEvent::Corrected { heard, sent });
        }
        if let Some(request) = request.filter(|_| !text.is_empty()) {
            self.answer_in_words(&request, text, cx);
            return;
        }
        let pictures = std::mem::take(&mut self.pictures);
        // What was read before is left for what comes now.
        self.list.scroll_to_end();
        self.problem = None;
        let say = Say {
            key: new_key(),
            text: heard.told_in(&text),
            pictures: pictures
                .iter()
                .map(|picture| picture.said.clone())
                .collect(),
        };
        let talker = self.terminal.talker();
        let saying = cx.background_spawn(async move { talker.say(say) });
        cx.spawn(async move |this, cx| {
            let Err(error) = saying.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // Nothing that was written is lost.
                if this.text.read(cx).text().is_empty() && this.pictures.is_empty() {
                    this.text.update(cx, |box_, cx| {
                        box_.write(&text, cx);
                        box_.put_heard(heard);
                    });
                    this.pictures = pictures;
                }
                this.refused("It was not sent", &error, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Escape: what the agent does stops. On the page of its project only the
    /// button does that, as the key is how one leaves the box there.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.choosing.take().is_some() {
            cx.notify();
            return;
        }
        if self.state.turn_unix_ms != 0 && !self.on_a_page {
            self.ask_for("It could not be stopped", Talker::interrupt, cx);
        }
    }

    fn take_back(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        // It is written again, to be changed: what is being written stays.
        if self.text.read(cx).text().is_empty() {
            self.text.update(cx, |written, cx| written.write(&text, cx));
        }
        let what = "It could not be taken back";
        self.ask_for(what, move |talker| talker.take_back(&key), cx);
    }

    fn answer(&mut self, request: &AgentRequest, answer: RequestAnswer, cx: &mut Context<Self>) {
        let id = request.id.clone();
        // It goes at once: the agent goes on, and what it asks next takes its
        // place.
        self.state.requests.retain(|known| known.id != id);
        let what = "The answer did not reach it";
        self.ask_for(what, move |talker| talker.answer(&id, answer), cx);
    }

    fn answer_in_words(&mut self, request: &AgentRequest, text: String, cx: &mut Context<Self>) {
        let is_one = matches!(&request.what, RequestKind::Questions(asked) if asked.len() == 1);
        let answer = if is_one {
            let mut answers = std::mem::take(&mut self.answers.1);
            if let Some(answer) = answers.first_mut() {
                answer.words = text;
            }
            RequestAnswer::Questions(answers)
        } else {
            RequestAnswer::Refused(text)
        };
        self.answer(request, answer, cx);
    }

    /// A choice of one of the questions was clicked.
    fn choose_answer(&mut self, question: usize, label: &str, several: bool) {
        let Some(answer) = self.answers.1.get_mut(question) else {
            return;
        };
        match answer.chosen.iter().position(|chosen| chosen == label) {
            Some(at) => {
                answer.chosen.remove(at);
            }
            None => {
                if !several {
                    answer.chosen.clear();
                }
                answer.chosen.push(label.to_owned());
            }
        }
    }

    fn set_choice(&mut self, choice: AgentChoice, cx: &mut Context<Self>) {
        let what = "The model stays as it is";
        self.ask_for(what, move |talker| talker.set_choice(choice), cx);
    }

    fn set_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.choosing = None;
        let what = "It asks as it did";
        self.ask_for(what, move |talker| talker.set_mode(&mode), cx);
    }

    // -------------------------------------------------------------- Reading

    fn read_older(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reading_older, true) {
            return;
        }
        let talker = self.terminal.talker();
        let reading = cx.background_spawn(async move { talker.read_older() });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading_older = false;
                if let Err(error) = read {
                    this.refused("What was before cannot be read", &error, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for all of what a step gave.
    fn read_output(&mut self, entry: u64, cx: &mut Context<Self>) {
        self.outputs.insert(entry, Output::Reading);
        let talker = self.terminal.talker();
        let reading = cx.background_spawn(async move { talker.read_output(entry) });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((text, cut)) => {
                        this.outputs.insert(entry, Output::Read { text, cut });
                    }
                    Err(error) => {
                        this.outputs.remove(&entry);
                        this.refused("It cannot be read", &error, cx);
                    }
                }
                this.remeasure(entry);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for all of what a request is about.
    fn read_asked(&mut self, request: String, cx: &mut Context<Self>) {
        self.whole = Some((request.clone(), Whole::Reading));
        let talker = self.terminal.talker();
        let id = request.clone();
        let reading = cx.background_spawn(async move {
            let asked = talker.read_asked(&id)?;
            Ok::<_, ClientError>((rows::asked(&asked), asked.left))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                // Something else may be asked by now.
                if !matches!(&this.whole, Some((id, _)) if *id == request) {
                    return;
                }
                this.whole = match read {
                    Ok((rows, left)) => Some((
                        request,
                        Whole::Read {
                            list: ListState::new(rows.len(), ListAlignment::Top, BEYOND),
                            rows: rows.into(),
                            zoom: zoom::Measured::default(),
                            left,
                        },
                    )),
                    Err(error) => {
                        this.refused("It cannot be read", &error, cx);
                        None
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ------------------------------------------------------------- Pictures

    /// Has the user choose files: a picture goes with what is written, and
    /// another file is named in it, for the agent to read.
    fn ask_for_files(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(files))) => this.add_files(files, cx),
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    this.problem = Some(format!("No file could be asked for: {error}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn add_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.problem = None;
        let (pictures, others): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|file| media_type(file).is_some());
        if !others.is_empty() && self.elsewhere {
            let words = "The agent is on another computer, which does not have this file: only a \
                         picture can go with what you write";
            self.problem = Some(words.to_owned());
        } else if !others.is_empty() {
            let mut text = self.text.read(cx).text().to_owned();
            for file in others {
                if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                    text.push(' ');
                }
                text.push_str(&format!("@{} ", file.display()));
            }
            self.text.update(cx, |written, cx| written.write(&text, cx));
        }
        let reading = cx.background_spawn(async move {
            let read = |file: PathBuf| {
                let media_type = media_type(&file).unwrap_or_default().to_owned();
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                let name = name.into_owned();
                match std::fs::read(&file) {
                    Ok(data) => Ok(Picture {
                        name,
                        said: SaidPicture { media_type, data },
                    }),
                    Err(error) => Err(format!("{name} cannot be read: {error}")),
                }
            };
            pictures.into_iter().map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                for picture in read {
                    match picture {
                        Ok(picture) => this.add_picture(picture),
                        Err(problem) => this.problem = Some(problem),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_picture(&mut self, picture: Picture) {
        if picture.said.data.len() > PICTURE_LIMIT {
            self.problem = Some(format!("{} is too large for the agent", picture.name));
        } else {
            self.pictures.push(picture);
        }
    }

    // ----------------------------------------------------------------- Keys

    /// The commands that are listed above the box.
    fn listed(&self, cx: &App) -> Vec<&AgentCommand> {
        if self.command.is_none() {
            return Vec::new();
        }
        rows::commands(self.text.read(cx).text(), &self.abilities)
    }

    /// Writes the name of a command: what it takes comes after it.
    fn take_command(&mut self, name: &str, cx: &mut Context<Self>) {
        let written = format!("/{name} ");
        self.text.update(cx, |text, cx| text.write(&written, cx));
        self.command = None;
    }

    /// The keys that are not for the box, or not always.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        if held.alt || held.platform || held.function {
            return;
        }
        let key = event.keystroke.key.as_str();
        let taken = match key {
            "c" if held.control => self.copy(cx),
            "v" if held.control => self.paste_picture(cx),
            "pageup" | "pagedown" => {
                let page = self.list.viewport_bounds().size.height * 0.85;
                self.list
                    .scroll_by(if key == "pageup" { -page } else { page });
                true
            }
            _ if held.control || held.shift => false,
            _ => self.on_key_of_list(key, window, cx),
        };
        if taken {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Goes through the commands that are listed.
    fn on_key_of_list(&mut self, key: &str, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let listed = self.listed(cx);
        let (Some(at), false) = (self.command, listed.is_empty()) else {
            return false;
        };
        let last = listed.len().min(COMMANDS_SHOWN) - 1;
        let at = at.min(last);
        match key {
            "up" => self.command = Some(at.checked_sub(1).unwrap_or(last)),
            "down" => self.command = Some(if at == last { 0 } else { at + 1 }),
            "escape" => self.command = None,
            "enter" | "tab" => {
                let name = listed[at].name.clone();
                // Written in full, it is sent as anything else.
                let is_whole = self.text.read(cx).text() == format!("/{name}");
                if key == "enter" && is_whole {
                    return false;
                }
                self.take_command(&name, cx);
            }
            _ => return false,
        }
        true
    }

    /// Copies what is selected on the page, if anything is.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected.as_ref().and_then(Selectable::text) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn paste_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut pasted = false;
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry {
                pasted = true;
                self.problem = None;
                self.add_picture(Picture {
                    name: "Pasted picture".to_owned(),
                    said: SaidPicture {
                        media_type: image.format.mime_type().to_owned(),
                        data: image.bytes.clone(),
                    },
                });
            }
        }
        pasted
    }

    /// What is written in the box.
    #[cfg(test)]
    pub(crate) fn written(&self, cx: &App) -> String {
        self.text.read(cx).text().to_owned()
    }

    /// Whether the conversation is at rest, and how many rows it has.
    #[cfg(test)]
    pub(crate) fn at_rest(&self) -> Option<usize> {
        let is = self.state.ready && self.state.turn_unix_ms == 0;
        is.then_some(self.rows.len())
    }

    /// How far what turns is, from 0 to 1.
    fn turn(&self, cx: &App) -> f32 {
        let since = cx.background_executor().now() - self.opened_at;
        (since.as_secs_f64() / super::TURN.as_secs_f64()).fract() as f32
    }
}

fn media_type(file: &Path) -> Option<&'static str> {
    let ending = file.extension()?.to_str()?.to_lowercase();
    let known = PICTURES.iter().find(|(known, _)| *known == ending);
    known.map(|(_, media_type)| *media_type)
}

/// What tells a message from every other one.
fn new_key() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{next}", now_unix_ms(), std::process::id())
}
