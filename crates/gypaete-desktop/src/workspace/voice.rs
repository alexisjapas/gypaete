//! Dictating in the window (ADR 0069): the key, where what is said goes,
//! and the models in the settings. What is heard is heard and written by
//! `gypaete-voice`, on the computer of this window, whichever computer the
//! terminal is on.
//!
//! What was said is put where one writes, and never sent: the user reads it
//! first. The microphone is open only while something shows it, and no
//! longer than what it is for has the keys.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, Focusable as _, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, ScrollHandle, Stateful, Task, WeakEntity, Window, canvas, div,
    point, prelude::*,
};
use gypaete_client::{
    Dictation, DictationNews, DownloadNews, VoiceCorrection, VoiceDownload, VoiceModel,
    forget_voice_corrections, language_of, learn_voice_corrections, remove_voice_model,
    voice_corrections, voice_models,
};

use super::look::{Look, Tip, chip, small};
use super::settings_page::{chooses, setting, settings_group, ticked_by_a_click};
use super::{Said, Workspace};
use crate::dictated::{Sign, on_one_line};
use crate::drawn::{Drawn, Named as _};
use crate::menu::Action;
use crate::settings;
use crate::terminal_view::TerminalView;
use crate::text_box::{self, TextBox};
use crate::theme::Words as _;
use crate::zoom::px;

/// The key, as it is said.
pub(crate) const KEY: &str = "Ctrl+Shift+Space";

/// Held for longer than this, the key is held while one speaks, and letting
/// go of it has what was said written; shorter, it was tapped, and is tapped
/// again at the end.
const TAP: Duration = Duration::from_millis(400);

/// The language that is found by the model.
const FOUND: &str = "any";

#[derive(Default)]
pub(super) struct Voice {
    /// The models that can be had, and why they are not known.
    models: Vec<VoiceModel>,
    unknown: Option<String>,
    /// What was learned from what the user corrected.
    corrections: Vec<VoiceCorrection>,
    /// They were asked for, and the answer came.
    listed: bool,
    fetching: Option<Fetching>,
    /// The program that hears and writes, while it is there.
    program: Option<Program>,
    speaking: Option<Speaking>,
    /// How far the settings are scrolled, and whether they were opened to
    /// choose a model, which is then brought into sight.
    pub(super) scroll: ScrollHandle,
    sought: Cell<bool>,
    /// How many times the user spoke: what comes of each is told by it.
    times: u64,
}

struct Fetching {
    model: VoiceModel,
    there: u64,
    _download: VoiceDownload,
    _news: Task<()>,
}

struct Program {
    dictation: Dictation,
    _news: Task<()>,
}

/// What the user is saying, or has just said.
struct Speaking {
    number: u64,
    into: Into,
    sign: Sign,
    /// When the key went down, until it is let go of.
    held: Option<Instant>,
}

/// Where what is said goes.
#[derive(Clone)]
enum Into {
    Box(WeakEntity<TextBox>),
    Terminal(WeakEntity<TerminalView>),
}

impl Into {
    fn has_the_keys(&self, window: &Window, cx: &App) -> bool {
        let handle = match self {
            Self::Box(text) => text.upgrade().map(|text| text.focus_handle(cx)),
            Self::Terminal(view) => view.upgrade().map(|view| view.focus_handle(cx)),
        };
        handle.is_some_and(|handle| handle.is_focused(window))
    }

    /// Shows what is known of what is said, or no longer does.
    fn show(&self, sign: Option<Sign>, cx: &mut App) {
        match self {
            Self::Box(text) => {
                let _ = text.update(cx, |text, cx| text.show_dictation(sign, cx));
            }
            Self::Terminal(view) => {
                let _ = view.update(cx, |view, cx| view.show_dictation(sign, cx));
            }
        }
    }

    /// Puts what was said there. `false` when it is gone.
    fn take(&self, words: &str, cx: &mut App) -> bool {
        match self {
            Self::Box(text) => text.update(cx, |text, cx| text.dictate(words, cx)),
            Self::Terminal(view) => view.update(cx, |view, _| view.dictate(words)),
        }
        .is_ok()
    }
}

/// The button under a box that has the user dictate in it.
pub(super) fn dictate_button(dictates: bool, drawn: &Drawn, look: Look) -> Stateful<Div> {
    let words = if dictates { "Dictating" } else { "Dictate" };
    let tip = format!("Say it, and read it before you send it ({KEY})");
    chip("dictate", dictates, look)
        .named(drawn, || "dictate".to_owned())
        .when(dictates, |chip| {
            chip.named(drawn, || "dictation".to_owned())
        })
        .relative()
        .flex_shrink_0()
        .text_size(px(13.))
        .tooltip(Tip::ours(tip, look))
        .child(words)
}

impl Workspace {
    // ------------------------------------------------------------ Speaking

    /// The keys of the dictation, before anything else has them. Whether it
    /// took the key.
    pub(super) fn dictation_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if key == "space" && held.control && held.shift && !held.alt && !held.platform {
            // One that is held comes again and again.
            if !event.is_held {
                self.dictate(None, Some(Instant::now()), window, cx);
            }
            return true;
        }
        let Some(speaking) = &self.voice.speaking else {
            return false;
        };
        match key {
            // What is being written is not there yet: an Enter would send
            // the rest without it.
            "enter" if !held.modified() => {
                if !speaking.sign.writing {
                    self.write_what_was_said(cx);
                }
                true
            }
            "escape" if !held.modified() => {
                self.forget_what_was_said(cx);
                true
            }
            _ => false,
        }
    }

    /// The key was held while one spoke, and is let go of.
    pub(super) fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "space" {
            return;
        }
        let speaking = self.voice.speaking.as_mut();
        let held = speaking.and_then(|speaking| speaking.held.take());
        if held.is_some_and(|since| since.elapsed() > TAP) {
            self.write_what_was_said(cx);
        }
    }

    /// Opens the microphone for what has the keys, or for `into`; closes it
    /// when it is open. Without a model, shows where one is chosen.
    pub(super) fn dictate(
        &mut self,
        into: Option<Entity<TextBox>>,
        held: Option<Instant>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(speaking) = &self.voice.speaking {
            if !speaking.sign.writing {
                self.write_what_was_said(cx);
            }
            return;
        }
        let into = into.or_else(|| text_box::with_the_keys(window, cx));
        let into = match into {
            Some(text) => Some(Into::Box(text.downgrade())),
            None => self
                .shown_view()
                .filter(|view| view.focus_handle(cx).is_focused(window))
                .map(|view| Into::Terminal(view.downgrade())),
        };
        // Nothing is being written anywhere.
        let Some(into) = into else {
            return;
        };
        if settings::current(cx).dictation.is_none() {
            self.open_settings(window, cx);
            self.voice.sought.set(true);
            return;
        }
        self.voice.times += 1;
        let number = self.voice.times;
        let asked = self
            .voice_program(window, cx)
            .and_then(|program| program.dictation.listen(number));
        if let Err(why) = asked {
            self.voice.program = None;
            self.not_dictated(why, window, cx);
            return;
        }
        let sign = Sign::new(settings::current(cx).animations);
        into.show(Some(sign.clone()), cx);
        self.voice.speaking = Some(Speaking {
            number,
            into,
            sign,
            held,
        });
        cx.notify();
    }

    /// The program that hears and writes, which is started with the model
    /// that is chosen if it is not there.
    fn voice_program(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<&mut Program, String> {
        let program = match self.voice.program.take() {
            Some(program) => program,
            None => {
                let chosen = settings::current(cx);
                let model = chosen.dictation.ok_or("no model is chosen")?;
                let language = chosen.dictation_language.unwrap_or_else(of_the_desktop);
                let (sender, news) = async_channel::unbounded();
                let program = &self.connector.voice_program;
                let dictation = Dictation::start(program, &model, &language, move |said| {
                    let _ = sender.try_send(said);
                })?;
                let news = cx.spawn_in(window, async move |this, cx| {
                    while let Ok(said) = news.recv().await {
                        let heard = this.update_in(cx, |this, window, cx| {
                            this.dictation_said(said, window, cx);
                        });
                        if heard.is_err() {
                            return;
                        }
                    }
                });
                Program {
                    dictation,
                    _news: news,
                }
            }
        };
        Ok(self.voice.program.insert(program))
    }

    /// Takes in what comes of what is said.
    fn dictation_said(&mut self, said: DictationNews, window: &mut Window, cx: &mut Context<Self>) {
        if let DictationNews::Over(over) = said {
            self.voice.program = None;
            let why = over.err();
            if let Some(why) = &why {
                log::warn!("the program that writes what is said ended: {why}");
            }
            if self.voice.speaking.is_some() {
                let why = why.unwrap_or_else(|| "the program that writes ended".to_owned());
                self.not_dictated(why, window, cx);
            }
            return;
        }
        let Some(speaking) = &mut self.voice.speaking else {
            return;
        };
        match said {
            DictationNews::Loud(of, loud) if of == speaking.number => {
                speaking.sign.hear(loud);
                speaking.into.show(Some(speaking.sign.clone()), cx);
            }
            DictationNews::Writing(of) if of == speaking.number => {
                speaking.sign.writing = true;
                speaking.into.show(Some(speaking.sign.clone()), cx);
            }
            DictationNews::Wrote(of, text) if of == speaking.number => {
                let into = speaking.into.clone();
                self.end_dictation(cx);
                let words = on_one_line(&text);
                if !words.is_empty() && !into.take(&words, cx) {
                    // Nothing that was said is lost.
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(words));
                    let refusal = Said::Refusal {
                        what: "What you dictated had nowhere to go".to_owned(),
                        why: "what it was for is closed. It can be pasted".to_owned(),
                    };
                    self.say(refusal, window, cx);
                }
            }
            DictationNews::Nothing(of) if of == speaking.number => {
                let why = "no voice came from the microphone. The sound settings of your desktop \
                           say which one is used";
                self.not_dictated(why.to_owned(), window, cx);
            }
            DictationNews::Failed(of, why) if of == speaking.number => {
                self.not_dictated(why, window, cx);
            }
            _ => {}
        }
    }

    fn not_dictated(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.end_dictation(cx);
        let refusal = Said::Refusal {
            what: "Nothing was dictated".to_owned(),
            why,
        };
        self.say(refusal, window, cx);
    }

    /// Nothing is being said any more.
    fn end_dictation(&mut self, cx: &mut Context<Self>) {
        if let Some(speaking) = self.voice.speaking.take() {
            speaking.into.show(None, cx);
            cx.notify();
        }
    }

    /// Closes the microphone, and has what it heard written.
    fn write_what_was_said(&mut self, cx: &mut Context<Self>) {
        let Some(speaking) = &mut self.voice.speaking else {
            return;
        };
        if speaking.sign.writing {
            return;
        }
        speaking.sign.writing = true;
        speaking.into.show(Some(speaking.sign.clone()), cx);
        if let Some(program) = &mut self.voice.program
            && let Err(why) = program.dictation.write(speaking.number)
        {
            // It says why it is gone by itself.
            log::warn!("{why}");
        }
        cx.notify();
    }

    fn forget_what_was_said(&mut self, cx: &mut Context<Self>) {
        if let (Some(program), Some(speaking)) = (&mut self.voice.program, &self.voice.speaking)
            && program.dictation.forget(speaking.number).is_err()
        {
            // Without it the microphone is closed.
            self.voice.program = None;
        }
        self.end_dictation(cx);
    }

    /// The microphone does not stay open behind the back of the user: when
    /// they go to something else, what they said is written where they said
    /// it.
    pub(super) fn watch_the_microphone(&mut self, window: &Window, cx: &mut Context<Self>) {
        let goes_on = self.voice.speaking.as_ref().is_none_or(|speaking| {
            speaking.sign.writing
                || (window.is_window_active() && speaking.into.has_the_keys(window, cx))
        });
        if !goes_on {
            self.write_what_was_said(cx);
        }
    }

    // ---------------------------------------------------------- The models

    /// Asks which models there are, away from the UI thread.
    pub(super) fn list_voice_models(&mut self, cx: &mut Context<Self>) {
        let program = self.connector.voice_program.clone();
        let listing = cx.background_spawn(async move {
            let corrections = voice_corrections(&program).unwrap_or_else(|why| {
                log::warn!("the corrections cannot be listed: {why}");
                Vec::new()
            });
            (voice_models(&program), corrections)
        });
        cx.spawn(async move |this, cx| {
            let (listed, corrections) = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.voice.listed = true;
                this.voice.corrections = corrections;
                match listed {
                    Ok(models) => (this.voice.models, this.voice.unknown) = (models, None),
                    Err(why) => this.voice.unknown = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Learns from what the user corrected before they sent it. Only pairs of
    /// words of code are kept, on this computer. `directory` is where the
    /// agent it was for works.
    pub(super) fn learn_from(
        &mut self,
        heard: &str,
        sent: &str,
        directory: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let program = self.connector.voice_program.clone();
        let (heard, sent) = (heard.to_owned(), sent.to_owned());
        cx.background_spawn(async move {
            let directory = directory.as_deref();
            if let Err(why) = learn_voice_corrections(&program, &heard, &sent, directory) {
                log::warn!("nothing was learned from a correction: {why}");
            }
        })
        .detach();
    }

    /// Forgets a correction, or all of them.
    pub(super) fn forget_corrections(
        &mut self,
        wrong: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let program = self.connector.voice_program.clone();
        let forgetting = cx
            .background_spawn(async move { forget_voice_corrections(&program, wrong.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let forgotten = forgetting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.list_voice_models(cx);
                if let Err(why) = forgotten {
                    let what = "It is still corrected".to_owned();
                    this.say(Said::Refusal { what, why }, window, cx);
                }
            });
        })
        .detach();
    }

    #[cfg(test)]
    pub(crate) fn has_voice_model(&self, name: &str) -> bool {
        self.voice
            .models
            .iter()
            .any(|model| model.name == name && model.here)
    }

    /// Dictates with a model, or with none when it is the one already. One
    /// that is not here is downloaded first.
    pub(crate) fn choose_voice_model(
        &mut self,
        model: &VoiceModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !model.here {
            self.fetch_voice_model(model.clone(), window, cx);
            return;
        }
        let name = model.name.clone();
        let change = move |settings: &mut settings::Settings| {
            let chosen = settings.dictation.as_ref() == Some(&name);
            settings.dictation = (!chosen).then_some(name);
        };
        self.change_dictation(change, cx);
    }

    /// The program that is there was started with what was chosen before.
    fn change_dictation(
        &mut self,
        change: impl FnOnce(&mut settings::Settings),
        cx: &mut Context<Self>,
    ) {
        self.forget_what_was_said(cx);
        self.voice.program = None;
        settings::change(change, cx);
        cx.notify();
    }

    fn fetch_voice_model(
        &mut self,
        model: VoiceModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One at a time.
        if self.voice.fetching.is_some() {
            return;
        }
        let (sender, news) = async_channel::unbounded();
        let program = &self.connector.voice_program;
        let started = VoiceDownload::start(program, &model.name, move |said| {
            let _ = sender.try_send(said);
        });
        let download = match started {
            Ok(download) => download,
            Err(why) => {
                self.not_fetched(&model, why, window, cx);
                return;
            }
        };
        let news = cx.spawn_in(window, async move |this, cx| {
            while let Ok(said) = news.recv().await {
                let heard = this.update_in(cx, |this, window, cx| {
                    this.download_said(said, window, cx);
                });
                if heard.is_err() {
                    return;
                }
            }
        });
        self.voice.fetching = Some(Fetching {
            model,
            there: 0,
            _download: download,
            _news: news,
        });
        cx.notify();
    }

    fn download_said(&mut self, said: DownloadNews, window: &mut Window, cx: &mut Context<Self>) {
        match said {
            DownloadNews::There(there) => {
                if let Some(fetching) = &mut self.voice.fetching {
                    fetching.there = there;
                }
                cx.notify();
            }
            DownloadNews::Over(over) => {
                let Some(fetching) = self.voice.fetching.take() else {
                    return;
                };
                self.list_voice_models(cx);
                match over {
                    // It was downloaded to be used.
                    Ok(()) => {
                        let name = fetching.model.name;
                        self.change_dictation(|settings| settings.dictation = Some(name), cx);
                    }
                    Err(why) => self.not_fetched(&fetching.model, why, window, cx),
                }
            }
        }
    }

    fn not_fetched(
        &mut self,
        model: &VoiceModel,
        why: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refusal = Said::Refusal {
            what: format!("{} was not downloaded", model.title),
            why,
        };
        self.say(refusal, window, cx);
    }

    /// Takes a model away from this computer, once the user agreed.
    pub(super) fn remove_voice(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if settings::current(cx).dictation.as_ref() == Some(&name) {
            self.change_dictation(|settings| settings.dictation = None, cx);
        }
        let program = self.connector.voice_program.clone();
        let removing = cx.background_spawn(async move { remove_voice_model(&program, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let removed = removing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.list_voice_models(cx);
                if let Err(why) = removed {
                    let what = "The model is still there".to_owned();
                    this.say(Said::Refusal { what, why }, window, cx);
                }
            });
        })
        .detach();
    }

    /// The models that write what is said, and the language one speaks, as
    /// they are in the settings.
    pub(super) fn voice_settings(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let sought = self.voice.sought.get().then(|| self.bring_into_sight(cx));
        if self.voice.listed {
            // All of it is there: the page is as long as it will be.
            self.voice.sought.set(false);
        }
        let colors = look.colors;
        let mut lines: Vec<AnyElement> = Vec::new();
        if let Some(why) = &self.voice.unknown {
            let words = format!("The models cannot be listed: {why}");
            let line = setting(words, "", look).text_color(colors.failed);
            lines.push(line.into_any_element());
        } else {
            let models = self.voice.models.iter().enumerate();
            lines.extend(models.map(|(index, model)| self.voice_model(index, model, look, cx)));
            lines.push(self.voice_language(look, cx));
            lines.push(self.voice_corrections(look, cx));
        }
        settings_group(
            "Dictation",
            Some(
                "Ctrl+Shift+Space where you write: what you say is written there, by this \
                 computer, and you send it. Your voice is not kept, and is sent nowhere.",
            ),
            lines,
            look,
        )
        .relative()
        .children(sought)
    }

    /// What scrolls the settings to where it is drawn.
    fn bring_into_sight(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (scroll, window) = (self.voice.scroll.clone(), cx.entity_id());
        canvas(
            move |bounds, _, cx| {
                let (page, before) = (scroll.bounds(), scroll.offset());
                let down = bounds.top() - page.top() - px(16.);
                scroll.set_offset(point(before.x, before.y - down));
                cx.notify(window);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .size_0()
    }

    fn voice_model(
        &self,
        index: usize,
        model: &VoiceModel,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = settings::current(cx).dictation.as_ref() == Some(&model.name);
        let fetching = self.voice.fetching.as_ref();
        let fetched = fetching.filter(|fetching| fetching.model.name == model.name);
        let words = match fetched {
            Some(fetching) => {
                let percent = fetching.there * 100 / model.bytes.max(1);
                format!("{percent} % · stop")
            }
            None if chosen => "chosen".to_owned(),
            None if model.here => "choose".to_owned(),
            None => format!("download {}", in_words(model.bytes)),
        };
        let about = format!(
            "{} {} Takes {} of memory while you dictate.",
            model.best_for,
            model.needs,
            in_words(model.memory)
        );
        // One that is downloaded keeps the others waiting.
        let waits = !model.here && fetching.is_some() && fetched.is_none();
        let choice = chip(("voice-model", index), chosen, look)
            .named(&self.drawn, || format!("voice:{}", model.name))
            .py(px(1.))
            .child(small(words));
        let line = setting(model.title.clone(), about, look).child(chooses().child(choice));
        if waits {
            return line.opacity(0.55).into_any_element();
        }
        let stops = fetched.is_some();
        let (clicked, removed) = (model.clone(), model.clone());
        ticked_by_a_click(line, look)
            .id(("voice-line", index))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if stops {
                    this.voice.fetching = None;
                    cx.notify();
                } else {
                    this.choose_voice_model(&clicked, window, cx);
                }
            }))
            .when(model.here, |line| {
                line.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let (name, title) = (removed.name.clone(), removed.title.clone());
                        let actions = vec![Action::RemoveVoice { name, title }];
                        this.open_menu(event.position, actions, window, cx);
                    }),
                )
            })
            .into_any_element()
    }

    /// What is put right by itself, for the user to read and to take away.
    fn voice_corrections(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let pairs = self
            .voice
            .corrections
            .iter()
            .enumerate()
            .map(|(index, pair)| {
                let wrong = pair.wrong.clone();
                chip(("voice-correction", index), false, look)
                    .named(&self.drawn, || format!("voice-correction:{}", pair.wrong))
                    .py(px(1.))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            let one = Action::ForgetCorrection(Some(wrong.clone()));
                            let actions = vec![one, Action::ForgetCorrection(None)];
                            this.open_menu(event.position, actions, window, cx);
                        }),
                    )
                    .child(small(format!("{} → {}", pair.wrong, pair.right)))
            });
        let about = if self.voice.corrections.is_empty() {
            "A word of code that you correct in a conversation, before you send it, is written \
             right the next time. Only such pairs of words are kept, on this computer."
        } else {
            "Learned from the words of code you corrected before you sent them. Kept on this \
             computer. A right click forgets one, or all of them."
        };
        setting("Corrections", about, look)
            .child(div().flex().flex_wrap().gap(px(6.)).children(pairs))
            .into_any_element()
    }

    fn voice_language(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let chosen = settings::current(cx).dictation_language;
        let chosen = chosen.unwrap_or_else(of_the_desktop);
        let mut languages = vec![FOUND.to_owned(), of_the_desktop(), "en".to_owned()];
        if !languages.contains(&chosen) {
            languages.push(chosen.clone());
        }
        let mut seen = Vec::new();
        languages.retain(|code| {
            let new = !seen.contains(code);
            seen.push(code.clone());
            new
        });
        let choices = languages.into_iter().enumerate().map(|(index, code)| {
            let words = if code == FOUND {
                "found by the model".to_owned()
            } else {
                name_of(&code)
            };
            chip(("voice-language", index), code == chosen, look)
                .named(&self.drawn, || format!("voice-language:{code}"))
                .py(px(1.))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let code = code.clone();
                    let change = |settings: &mut settings::Settings| {
                        settings.dictation_language = Some(code);
                    };
                    this.change_dictation(change, cx);
                }))
                .child(small(words).ours())
        });
        let about = "The one you speak most, even with words of another in it. Found by itself, a \
                     short sentence can be taken for another one.";
        setting("Language", about, look)
            .child(chooses().flex_wrap().children(choices))
            .into_any_element()
    }
}

/// The language of the desktop, or what has it found.
fn of_the_desktop() -> String {
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|lang| !lang.is_empty()));
    let language = lang.as_deref().and_then(language_of);
    language.unwrap_or(FOUND).to_owned()
}

/// What a language is called, for the most likely ones.
fn name_of(code: &str) -> String {
    let name = match code {
        "fr" => "French",
        "en" => "English",
        "de" => "German",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "nl" => "Dutch",
        "pl" => "Polish",
        other => other,
    };
    name.to_owned()
}

/// A size as one reads it: 335 MB, 1.4 GB.
pub(super) fn in_words(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 1000. {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.1} GB", megabytes / 1000.)
    }
}
