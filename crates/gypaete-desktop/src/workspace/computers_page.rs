//! The page of the other computers (ADR 0062), in the place of the
//! terminal as the settings are: whether this computer lets the paired ones
//! in, the computers it is paired with, and those of the local network that
//! can be. The indicator under the list opens it.
//!
//! While the page is shown, the others see this computer: a click on one
//! asks it to pair, and one that asks this one is shown here, with the six
//! digits to compare (ADR 0051 and 0067). Two computers without a network in
//! common pair by a line of text.
//!
//! What is changed is asked of the link, which writes the list of the
//! computers and then says, as it does for any change, what it is now.

use gpui::{
    AnyElement, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId, Entity, MouseButton,
    MouseDownEvent, Pixels, SharedString, Subscription, Task, Window, canvas, div, fill, point,
    prelude::*,
};
use gypaete_client::software::Release;
use gypaete_client::{
    Anywhere, AskedBy, ComputerStatus, LinkStatus, PageShown, Pairing, PairingNews, QrCode,
    ask_link, link_is_running, link_program, replace_link, start_link,
};

use super::Said;
use super::Workspace;
use super::look::{Look, SECTION_TITLE_SIZE, button, chip, small, tick_box};
use super::others::Other;
use super::questions::box_inks;
use crate::describe;
use crate::drawn::Named as _;
use crate::menu::Action;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::{PAGE_TITLE_SIZE, TITLE_FONT, Words};
use crate::zoom::px;

/// What the line the other computer shows starts with, when it is copied
/// with the command that types it in a terminal.
const COMMAND: &str = "gypaete pair with ";

/// What the user agrees to (ADR 0068), said wherever they choose; the
/// commands of the link say the same.
const WHAT_A_RELAY_IS: &str = "When your computers are on different networks, they talk through a \
                               relay: a server on the Internet, run by the company number 0 \
                               unless you choose your own. This computer stays connected to it \
                               all the time, at home too. The relay sees the Internet addresses \
                               of your computers, when they are connected and how much they \
                               exchange, never what.";

/// A pairing asked for in this window, while it lasts, and what came of
/// it until the user closes it.
pub(crate) struct PairingShown {
    /// What the link was asked; dropping it ends the pairing.
    handle: Option<Pairing>,
    /// The number of the request, when another computer asked for it.
    request: Option<u64>,
    /// It is for a phone, which reads a code of this window (ADR 0070).
    for_phone: bool,
    pub(crate) step: Step,
    /// The box in which the line of the other computer is pasted.
    line: Option<(Entity<TextBox>, Subscription)>,
    /// Whether the computers are to reach each other from anywhere, which
    /// is asked with the code unless the user said it before.
    pub(crate) anywhere: bool,
    /// What takes in what the pairing says.
    _news: Option<Task<()>>,
}

/// What a pairing starts with.
enum Begins {
    /// This computer waits for another one, which is given its line.
    Asked,
    /// This computer waits for a phone, which reads its code.
    ForPhone,
    /// This computer goes to another one, called so until it says its name.
    Joining(AskedBy, String),
}

/// What has the others see this computer, for as long as it is kept.
#[derive(Default)]
pub(crate) struct Seen {
    page: Option<PageShown>,
    /// The link hung up, or could not be asked: another one is, once it
    /// says something.
    pub(super) over: bool,
    /// What takes in the requests of the others.
    _requests: Option<Task<()>>,
}

impl Seen {
    pub(super) fn is_over(&mut self) {
        *self = Self {
            over: true,
            ..Self::default()
        };
    }
}

/// Where a pairing is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// This computer was asked to be paired: the link is told.
    Starting,
    /// It waits for the other computer, which is given this line.
    Waiting { line: String },
    /// The two share no network: this computer shows a line, or that of the
    /// other one is pasted.
    ByLine,
    /// The other computer is being reached.
    Joining { with: String },
    /// Both computers show this code. `answered`: the user said it.
    Code {
        code: String,
        from: String,
        answered: bool,
    },
    /// It ended: the other computer is paired, under this name here.
    Paired(String),
    /// It ended without a pairing: why, and what can be done about it.
    NotPaired { why: String, help: Option<String> },
}

impl Workspace {
    /// Shows the other computers in the place of the terminal.
    pub(crate) fn open_computers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.in_settings = true;
        self.others.shown = true;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Whether the page of the computers is the one shown.
    pub(crate) fn computers_are_shown(&self) -> bool {
        self.in_settings && self.others.shown
    }

    /// Asks the link for this computer to be paired with another one.
    pub(crate) fn ask_to_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_pairing(Begins::Asked, window, cx);
    }

    /// Asks the link for a phone to be paired with this computer.
    pub(crate) fn ask_a_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_pairing(Begins::ForPhone, window, cx);
    }

    /// Whether a name of the list is that of a phone.
    pub(crate) fn is_a_phone(&self, name: &str) -> bool {
        self.phones().iter().any(|phone| phone.name == name)
    }

    fn phones(&self) -> &[ComputerStatus] {
        let link = self.others.link.as_ref();
        link.and_then(|link| link.phones.as_deref())
            .unwrap_or_default()
    }

    /// Asks a computer of the local network to pair with this one.
    pub(crate) fn pair_with(
        &mut self,
        name: String,
        asked: AskedBy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_pairing(Begins::Joining(asked, name), window, cx);
    }

    /// Has the others see this computer while the page is shown, and no
    /// longer (ADR 0067). The link is started for it, unless this window is
    /// a trial.
    pub(super) fn be_seen_on_the_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.computers_are_shown() {
            if self.others.seen.take().is_some() {
                // Left without an answer, which is a no.
                self.others
                    .pairing
                    .take_if(|pairing| pairing.request.is_some());
            }
            return;
        }
        if self.others.seen.is_some()
            || (self.others.link.is_none() && !self.connector.starts_daemon)
        {
            return;
        }
        let (sender, requests) = async_channel::unbounded();
        let directory = self.connector.runtime_dir.clone();
        let asking = cx.background_spawn(async move {
            PageShown::show(&directory, &link_program(), move |said| {
                let _ = sender.try_send(said);
            })
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let shown = asking.await;
            let alive = this.update(cx, |this, _| {
                let Some(seen) = &mut this.others.seen else {
                    return;
                };
                match shown {
                    Ok(page) => seen.page = Some(page),
                    Err(error) => {
                        log::warn!("the others do not see this computer: {}", describe(&error));
                        seen.over = true;
                    }
                }
            });
            if alive.is_err() {
                return;
            }
            while let Ok(said) = requests.recv().await {
                let alive = this.update(cx, |this, cx| match said {
                    Some((number, news)) => this.request_said(number, news, cx),
                    None => {
                        if let Some(seen) = &mut this.others.seen {
                            seen.over = true;
                        }
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.others.seen = Some(Seen {
            _requests: Some(task),
            ..Seen::default()
        });
    }

    /// Takes in what the link says of a request of another computer.
    fn request_said(&mut self, number: u64, news: PairingNews, cx: &mut Context<Self>) {
        if let PairingNews::Code { code, from } = news {
            // What was being pasted is there again after it.
            let line = self.others.pairing.take().and_then(|before| before.line);
            self.others.pairing = Some(PairingShown {
                handle: None,
                request: Some(number),
                for_phone: false,
                step: Step::Code {
                    code,
                    from,
                    answered: false,
                },
                line,
                anywhere: true,
                _news: None,
            });
        } else if let Some(pairing) = &mut self.others.pairing
            && pairing.request == Some(number)
        {
            pairing.step = Step::of(news);
        }
        cx.notify();
    }

    /// Offers what pairs two computers without a network in common: a line
    /// to show here, or a box for the one of the other computer.
    pub(crate) fn pair_by_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let look_inks = box_inks(self.look(window, cx));
        let text = cx.new(|cx| TextBox::new("", "gypaete-pair:…", look_inks, cx));
        let subscription =
            cx.subscribe_in(&text, window, |this, text, event, window, cx| match event {
                TextBoxEvent::Changed => cx.notify(),
                TextBoxEvent::Done => {
                    let line = text.read(cx).text().to_owned();
                    this.join_line(line, window, cx);
                }
                TextBoxEvent::Cancelled => window.focus(&this.focus_handle, cx),
            });
        self.others.pairing = Some(PairingShown {
            handle: None,
            request: None,
            for_phone: false,
            step: Step::ByLine,
            line: Some((text, subscription)),
            anywhere: true,
            _news: None,
        });
        cx.notify();
    }

    /// Pairs this computer with the one that shows the `line` pasted here.
    pub(crate) fn join_line(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        let line = line.trim();
        let line = line.strip_prefix(COMMAND).unwrap_or(line).trim().to_owned();
        if line.is_empty() {
            return;
        }
        self.pair_with(
            "the other computer".to_owned(),
            AskedBy::Line(line),
            window,
            cx,
        );
    }

    fn start_pairing(&mut self, begins: Begins, window: &mut Window, cx: &mut Context<Self>) {
        let (sender, news) = async_channel::unbounded();
        let directory = self.connector.runtime_dir.clone();
        let step = match &begins {
            Begins::Asked | Begins::ForPhone => Step::Starting,
            Begins::Joining(_, with) => Step::Joining { with: with.clone() },
        };
        let for_phone = matches!(begins, Begins::ForPhone);
        let starting = cx.background_spawn(async move {
            let told = move |news| {
                let _ = sender.try_send(news);
            };
            match begins {
                Begins::Asked => Pairing::ask(&directory, &link_program(), told),
                Begins::ForPhone => Pairing::ask_a_phone(&directory, &link_program(), told),
                Begins::Joining(AskedBy::Line(line), _) => {
                    Pairing::join(&directory, &link_program(), &line, told)
                }
                Begins::Joining(AskedBy::Key(key), _) => {
                    Pairing::request(&directory, &link_program(), &key, told)
                }
            }
        });
        // Dropped with the pairing: nothing of an earlier one is taken in.
        let news = cx.spawn_in(window, async move |this, cx| {
            let started = starting.await;
            let alive = this.update_in(cx, |this, window, cx| match started {
                Ok(handle) => {
                    if let Some(pairing) = this.others.pairing.as_mut() {
                        pairing.handle = Some(handle);
                    }
                }
                Err(error) => {
                    let why = describe(&error);
                    this.pairing_said(PairingNews::Ended { why, help: None }, window, cx);
                }
            });
            if alive.is_err() {
                return;
            }
            while let Ok(news) = news.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.pairing_said(news, window, cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.others.pairing = Some(PairingShown {
            handle: None,
            request: None,
            for_phone,
            step,
            line: None,
            anywhere: true,
            _news: Some(news),
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Takes in what the pairing says.
    fn pairing_said(&mut self, news: PairingNews, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pairing) = self.others.pairing.as_mut() else {
            return;
        };
        let code_comes = matches!(news, PairingNews::Code { .. });
        pairing.step = Step::of(news);
        if matches!(pairing.step, Step::Paired(_) | Step::NotPaired { .. }) {
            pairing.handle = None;
        }
        // What the box said is done once there is a computer to reach.
        let paired = matches!(pairing.step, Step::Paired(_));
        let anywhere = pairing.anywhere;
        if paired && self.anywhere_is_to_be_asked() {
            self.set_anywhere(anywhere, window, cx);
        }
        // The user compares the codes on both screens: this one shows it,
        // whatever was looked at meanwhile.
        if code_comes && !self.computers_are_shown() {
            self.open_computers(window, cx);
        }
        cx.notify();
    }

    /// Says whether the code is the same on both computers.
    pub(crate) fn answer_pairing(
        &mut self,
        same: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pairing) = self.others.pairing.as_mut() else {
            return;
        };
        let Step::Code { answered, .. } = &mut pairing.step else {
            return;
        };
        let told = match pairing.request {
            None => pairing.handle.as_ref().map(|handle| handle.answer(same)),
            Some(number) => {
                let page = self
                    .others
                    .seen
                    .as_ref()
                    .and_then(|seen| seen.page.as_ref());
                page.map(|page| page.answer(number, same))
            }
        };
        if pairing.request.is_some() && !same {
            // Nothing more is to be said of what the user refused.
            self.close_pairing(cx);
            window.focus(&self.focus_handle, cx);
            return;
        }
        match told {
            Some(Ok(())) => *answered = true,
            Some(Err(error)) => {
                pairing.step = Step::NotPaired {
                    why: format!("the link was not told: {error}"),
                    help: None,
                };
                pairing.handle = None;
            }
            None => {}
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Ends the pairing, or takes away what came of it.
    pub(crate) fn close_pairing(&mut self, cx: &mut Context<Self>) {
        // A request came while a line was being pasted: the box is back.
        let interrupted = self
            .others
            .pairing
            .take()
            .filter(|pairing| pairing.request.is_some() && pairing.line.is_some());
        self.others.pairing = interrupted.map(|pairing| PairingShown {
            request: None,
            step: Step::ByLine,
            ..pairing
        });
        cx.notify();
    }

    /// Makes this computer open, closed or offline (ADR 0062).
    pub(crate) fn set_presence(
        &mut self,
        presence: Presence,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Accepting first: leaving offline then opens as it was chosen.
        let requests = match presence {
            Presence::Offline => vec![serde_json::json!({"ask": "offline", "on": true})],
            Presence::Open | Presence::Closed => vec![
                serde_json::json!({"ask": "accept", "on": presence == Presence::Open}),
                serde_json::json!({"ask": "offline", "on": false}),
            ],
        };
        self.ask_the_link(requests, "Nothing was changed", window, cx);
    }

    /// Whether the user was never asked if this computer is to be reached
    /// from anywhere, and the link can be told.
    fn anywhere_is_to_be_asked(&self) -> bool {
        let link = self.others.link.as_ref();
        link.is_some_and(|link| link.anywhere == Anywhere::NotSaid)
    }

    /// Reaches the paired computers from other networks too, through a relay
    /// when there is no direct way, or not (ADR 0068).
    pub(crate) fn set_anywhere(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let request = serde_json::json!({"ask": "anywhere", "on": on});
        self.ask_the_link(vec![request], "Nothing was changed", window, cx);
    }

    /// Refuses a paired computer until it is connected again, or connects
    /// it again (ADR 0062).
    pub(crate) fn disconnect_other_computer(
        &mut self,
        name: String,
        disconnected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = if disconnected {
            format!("{name} was not disconnected")
        } else {
            format!("{name} was not connected")
        };
        let ask = if disconnected {
            "disconnect"
        } else {
            "connect"
        };
        let request = serde_json::json!({"ask": ask, "name": name});
        self.ask_the_link(vec![request], &what, window, cx);
    }

    /// Forgets a paired computer, once the user agreed to it.
    pub(crate) fn forget_other_computer(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("{name} was not forgotten");
        let request = serde_json::json!({"ask": "forget", "name": name});
        self.ask_the_link(vec![request], &what, window, cx);
    }

    /// Asks the link to change the list of the computers, starting it if it
    /// does not run, one request after the other. What changed comes as the
    /// link says it.
    fn ask_the_link(
        &mut self,
        requests: Vec<serde_json::Value>,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = self.connector.runtime_dir.clone();
        let asking = cx.background_spawn(async move {
            if !link_is_running(&directory) {
                start_link(&link_program(), &directory).map_err(|error| describe(&error))?;
            }
            for request in requests {
                match ask_link(&directory, request) {
                    Ok(Some(_)) => {}
                    Ok(None) => return Err("the link does not run".to_owned()),
                    Err(error) => return Err(error.to_string()),
                }
            }
            Ok(())
        });
        let what = what.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            if let Err(why) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.say(Said::Refusal { what, why }, window, cx);
                });
            }
        })
        .detach();
    }

    /// Starts the link, or puts the one of this window in the place of a
    /// link of another build (ADR 0062).
    pub(crate) fn restart_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.connector.runtime_dir.clone();
        let starting = cx.background_spawn(async move {
            let program = link_program();
            if link_is_running(&directory) {
                replace_link(&program, &directory).map(|_| ())
            } else {
                start_link(&program, &directory)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = starting.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: "The link was not started".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// The page, in the place of the terminal.
    pub(super) fn computers_page(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let link = self.others.link.as_ref();
        let mut here = vec![
            line(
                format!("Gypaete {}", Release::here()),
                "The version of this window, with which those of the other computers are compared.",
                look,
            )
            .into_any_element(),
        ];
        match link {
            None => here.push(
                line(
                    "The link does not run",
                    "It carries the connections between this computer and the others.",
                    look,
                )
                .child(
                    chooses().child(
                        button("start-link", "Start it", false, look)
                            .named(&self.drawn, || "start-link".to_owned())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.restart_link(window, cx);
                            })),
                    ),
                )
                .into_any_element(),
            ),
            Some(link) => {
                let now = Presence::of(link);
                let choices = Presence::ALL.map(|presence| {
                    chip(("presence", presence as usize), presence == now, look)
                        .named(&self.drawn, || format!("presence:{}", presence.name()))
                        .py(px(1.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if presence != now {
                                this.set_presence(presence, window, cx);
                            }
                        }))
                        .child(small(presence.name()).ours())
                });
                let does = now.does();
                here.push(
                    line("Others come in", does, look)
                        .child(chooses().children(choices))
                        .into_any_element(),
                );
                if let Some(trouble) = link.trouble.as_ref().filter(|_| !link.offline) {
                    here.push(
                        line(format!("Nobody comes in: {trouble}"), "", look)
                            .text_color(colors.failed)
                            .into_any_element(),
                    );
                }
                here.extend(self.anywhere_line(link, look, cx));
                // Unless the build of this window cannot be told.
                if self.others.link_build.is_some() && link.build != self.others.link_build {
                    here.push(
                        line(
                            "Another build of the link runs",
                            "The connections to the other computers end for a moment while it \
                             is replaced.",
                            look,
                        )
                        .child(
                            chooses().child(
                                button("restart-link", "Restart the link", false, look)
                                    .named(&self.drawn, || "restart-link".to_owned())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.restart_link(window, cx);
                                    })),
                            ),
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        let title = match link.and_then(|link| link.name.as_deref()) {
            Some(name) => format!("This computer, {name}"),
            None => "This computer".to_owned(),
        };
        let mut paired: Vec<AnyElement> = self
            .others
            .computers
            .iter()
            .enumerate()
            .map(|(index, other)| self.computer_line(index, other, look, cx))
            .collect();
        if paired.is_empty() {
            paired.push(
                line("None yet", "", look)
                    .text_color(colors.dim)
                    .into_any_element(),
            );
        }
        // Whether it is a phone that is being paired, if anything is.
        let pairs = self.others.pairing.as_ref().map(|it| it.for_phone);
        let done = button("computers-done", "Done", true, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.close_settings(window, cx)),
        );
        let page = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .gap(if look.compact { px(12.) } else { px(22.) })
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .child("Computers"),
            )
            .child(group(title, here, look))
            .child(group("Paired with it".to_owned(), paired, look))
            // While something is paired, the other part would push the code
            // to compare out of sight.
            .when(pairs != Some(false), |page| {
                page.child(self.phones_part(look, cx))
            })
            .when(pairs != Some(true), |page| {
                page.child(self.network_part(look, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(done)
                    .child(small("Esc closes this too").text_color(colors.dim)),
            );
        div()
            .id("computers-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p(if look.compact { px(14.) } else { px(32.) })
            .child(page)
            .into_any_element()
    }

    /// Whether the paired computers are reached from anywhere: a question
    /// until the user says, once a computer is paired. Nothing for a link
    /// that is too old to know of it.
    fn anywhere_line(
        &self,
        link: &LinkStatus,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = match link.anywhere {
            Anywhere::Unknown => return None,
            Anywhere::NotSaid if link.computers.is_empty() && self.phones().is_empty() => {
                return None;
            }
            Anywhere::NotSaid => None,
            Anywhere::Said(on) => Some(on),
        };
        let title = match now {
            None => "Reach each other from anywhere?",
            Some(_) => "Reach each other from anywhere",
        };
        let choices = [true, false].map(|on| {
            let words = if on { "Yes" } else { "No" };
            // Yes is chosen beforehand while it is a question.
            chip(("anywhere", usize::from(on)), now == Some(on), look)
                .named(&self.drawn, || format!("anywhere:{words}"))
                .py(px(1.))
                .when(now.is_none() && on, |chip| {
                    chip.border_color(look.colors.accent)
                        .text_color(look.colors.text)
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if now != Some(on) {
                        this.set_anywhere(on, window, cx);
                    }
                }))
                .child(small(words).ours())
        });
        let does = anywhere_in_words(link);
        Some(
            line(title, &does, look)
                .child(chooses().children(choices))
                .into_any_element(),
        )
    }

    /// A paired computer: whether it is connected, and its menu.
    fn computer_line(
        &self,
        index: usize,
        other: &Other,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let offline = self.others.link.as_ref().is_some_and(|link| link.offline);
        let version = version_in_words(other, &Release::here()).map(|(words, differs)| {
            small(words)
                .text_color(if differs { colors.text } else { colors.dim })
                .ours()
                .into_any_element()
        });
        let words = small(computer_in_words(other, offline))
            .text_color(colors.dim)
            .ours()
            .into_any_element();
        self.paired_line(
            ("computer", index),
            other.computer.name().unwrap_or_default(),
            (other.status.is_connected(), other.status.disconnected),
            std::iter::once(words).chain(version).collect(),
            look,
            cx,
        )
    }

    /// What is paired with this computer, a line: whether it is connected,
    /// what is said of it, and its menu. `is` is whether it is connected, and
    /// whether the user disconnected it.
    fn paired_line(
        &self,
        id: (&'static str, usize),
        name: &str,
        is: (bool, bool),
        said: Vec<AnyElement>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let (connected, disconnected) = is;
        let name = name.to_owned();
        let connect = disconnected.then(|| {
            let name = name.clone();
            button(
                ElementId::from((ElementId::from(id), "connect")),
                "Connect",
                false,
                look,
            )
            .named(&self.drawn, || format!("connect-computer:{name}"))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.disconnect_other_computer(name.clone(), false, window, cx);
            }))
        });
        let dot = div()
            .flex_shrink_0()
            .size(px(7.))
            .rounded_full()
            .when(connected, |dot| dot.bg(colors.done))
            .when(!connected, |dot| {
                dot.border_1().border_color(colors.dim_on_stone)
            });
        let menu = div()
            .id(ElementId::from((ElementId::from(id), "menu")))
            .named(&self.drawn, || format!("computer-menu:{name}"))
            .flex_shrink_0()
            .px(px(8.))
            .rounded(px(5.))
            .cursor_pointer()
            .text_color(colors.dim)
            .hover(move |style| style.text_color(colors.text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let name = name.clone();
                    move |this, event: &MouseDownEvent, window, cx| {
                        let actions = vec![
                            Action::DisconnectComputer {
                                name: name.clone(),
                                disconnected: !disconnected,
                            },
                            Action::ForgetComputer(name.clone()),
                        ];
                        this.open_menu(event.position, actions, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .child("⋯");
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(9.))
            .child(dot)
            .child(div().flex_shrink_0().child(SharedString::from(name)))
            .child(
                div()
                    .flex_grow(1.)
                    .flex_basis(px(150.))
                    .min_w_0()
                    .children(said),
            )
            .children(connect)
            .child(menu)
            .into_any_element()
    }

    /// The phones that reach this computer, and how one more does; the
    /// pairing of one under them while it lasts.
    fn phones_part(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        const TITLE: &str = "Phones";
        let phones = self.phones();
        let mut lines: Vec<AnyElement> = phones
            .iter()
            .enumerate()
            .map(|(index, phone)| self.phone_line(index, phone, look, cx))
            .collect();
        let link = self.others.link.as_ref();
        let pairing = self.others.pairing.as_ref();
        let why_not = match link {
            None => Some("The link has to run first."),
            Some(link) if link.phones.is_none() => {
                Some("The link that runs knows of no phone: restart it first, above.")
            }
            Some(link) if link.offline || !link.wants_to_accept => {
                Some("This computer lets nobody in now: open it first, above.")
            }
            Some(_) => None,
        };
        if pairing.is_none() {
            let does = why_not.unwrap_or(
                "It reads a code with its camera, then shows what waits for you here, and the \
                 terminals.",
            );
            let asks = why_not.is_none().then(|| {
                button("pair-phone", "Pair a phone", phones.is_empty(), look)
                    .named(&self.drawn, || "pair-phone".to_owned())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.ask_a_phone(window, cx);
                    }))
            });
            let title = if phones.is_empty() {
                "None yet"
            } else {
                "Another one"
            };
            lines.push(
                line(title, does, look)
                    .children(asks.map(|asks| chooses().child(asks)))
                    .into_any_element(),
            );
        }
        let part = if lines.is_empty() {
            titled(TITLE.to_owned())
        } else {
            group(TITLE.to_owned(), lines, look)
        };
        part.children(pairing.map(|pairing| self.pairing_box(pairing, look, cx)))
            .into_any_element()
    }

    /// A paired phone: whether it is connected, and its menu.
    fn phone_line(
        &self,
        index: usize,
        phone: &ComputerStatus,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let how = match (
            phone.disconnected,
            phone.is_connected(),
            phone.through_relay,
        ) {
            (true, ..) => "Disconnected here",
            (_, true, Some(true)) => "Connected through a relay",
            (_, true, Some(false)) => "Connected directly",
            (_, true, None) => "Connected",
            // It is only while the application is looked at.
            (_, false, _) => "Not looking now",
        };
        self.paired_line(
            ("phone", index),
            &phone.name,
            (phone.is_connected(), phone.disconnected),
            vec![
                small(how)
                    .text_color(look.colors.dim)
                    .ours()
                    .into_any_element(),
            ],
            look,
            cx,
        )
    }

    /// The computers of the local network that can be paired with this one,
    /// or the pairing under way in their place.
    fn network_part(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        const TITLE: &str = "On this network";
        let words = |words: String| {
            small(words)
                .px(px(2.))
                .mt(px(2.))
                .text_color(colors.dim)
                .ours()
        };
        if let Some(pairing) = &self.others.pairing {
            return titled(TITLE.to_owned())
                .child(self.pairing_box(pairing, look, cx))
                .into_any_element();
        }
        let link = self.others.link.as_ref();
        if link.is_some_and(|link| link.offline) {
            let offline =
                "Offline, this computer pairs with none: it does once it is open or closed.";
            return titled(TITLE.to_owned())
                .child(words(offline.to_owned()))
                .into_any_element();
        }
        let near = link.iter().flat_map(|link| &link.pairable);
        let mut lines: Vec<AnyElement> = near
            .enumerate()
            .map(|(index, computer)| {
                let (name, asked) = (computer.name.clone(), computer.asked.clone());
                line(computer.name.clone(), "", look)
                    .child(
                        chooses().child(
                            button(("pair-with", index), "Pair", true, look)
                                .named(&self.drawn, || format!("pair-with:{}", computer.name))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.pair_with(name.clone(), asked.clone(), window, cx);
                                })),
                        ),
                    )
                    .into_any_element()
            })
            .collect();
        if lines.is_empty() {
            lines.push(
                line(
                    "None seen: open the page \u{201c}Computers\u{201d} on the other one",
                    "",
                    look,
                )
                .text_color(colors.dim)
                .into_any_element(),
            );
        }
        group(TITLE.to_owned(), lines, look)
            .children(link.and_then(how_seen).map(words))
            .child(
                div().mt(px(2.)).flex().child(
                    button("pair-by-line", "Not on the same network?", false, look)
                        .named(&self.drawn, || "pair-by-line".to_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.pair_by_line(window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    /// A pairing under way, and what came of it.
    fn pairing_box(
        &self,
        pairing: &PairingShown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let cancel = |words: &'static str| {
            button("pairing-cancel", words, false, look)
                .named(&self.drawn, || "pairing-cancel".to_owned())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_pairing(cx)))
        };
        let said = |words: String| div().child(SharedString::from(words)).ours();
        let mut content = div().flex().flex_col().gap(px(8.));
        let mut buttons = div().flex().flex_wrap().justify_end().gap(px(8.));
        match &pairing.step {
            Step::Starting => {
                content = content.child(said("Asking the link…".to_owned()));
                buttons = buttons.child(cancel("Cancel"));
            }
            Step::Waiting { line } if pairing.for_phone => {
                let copied = line.clone();
                content = content
                    .child(said(
                        "On the phone, open Gypaete, choose \u{201c}Pair a computer\u{201d} and \
                         point it at this code. It lasts two minutes, and is only for you: \
                         whoever reads it can ask to be paired."
                            .to_owned(),
                    ))
                    .children(QrCode::of(line).map(|code| {
                        div()
                            .named(&self.drawn, || "phone-code".to_owned())
                            .flex()
                            .justify_center()
                            .py(px(6.))
                            .child(phone_code(code))
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                small("Without a camera, paste its line on the phone.")
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .text_color(colors.dim)
                                    .ours(),
                            )
                            .child(
                                button("copy-line", "Copy the line", false, look)
                                    .named(&self.drawn, || "copy-line".to_owned())
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                    }),
                            ),
                    );
                buttons = buttons.child(cancel("Cancel"));
            }
            Step::Waiting { line } => {
                let copied = line.clone();
                content = content
                    .child(said(
                        "On the other computer, open Computers, click \u{201c}Not on the same \
                         network?\u{201d} and paste this line. It lasts two minutes."
                            .to_owned(),
                    ))
                    .child(
                        small("In a terminal, it goes after gypaete pair with.")
                            .text_color(colors.dim)
                            .ours(),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                small(line.clone())
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .overflow_hidden(),
                            )
                            .child(
                                button("copy-line", "Copy", false, look)
                                    .named(&self.drawn, || "copy-line".to_owned())
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                    }),
                            ),
                    );
                buttons = buttons.child(cancel("Cancel"));
            }
            Step::ByLine => {
                content = content
                    .child(said(
                        "One of the two computers shows a line, which is pasted on the other."
                            .to_owned(),
                    ))
                    .child(
                        div().flex().child(
                            button("pair-computer", "Show a line", false, look)
                                .named(&self.drawn, || "pair-computer".to_owned())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.ask_to_pair(window, cx);
                                })),
                        ),
                    )
                    .child(
                        small("Or paste the line of the other one, then Enter:")
                            .text_color(colors.dim)
                            .ours(),
                    );
                if let Some((text, _)) = &pairing.line {
                    content = content.child(
                        div()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(colors.line)
                            .bg(colors.background)
                            .child(text.clone()),
                    );
                }
                buttons = buttons.child(cancel("Cancel"));
            }
            Step::Joining { with } => {
                content = content.child(said(format!("Reaching {with}…")));
                buttons = buttons.child(cancel("Cancel"));
            }
            Step::Code {
                code,
                from,
                answered,
            } => {
                content = content
                    .child(said(if pairing.request.is_some() {
                        format!(
                            "A computer called {from} asks to be paired with this one. Its \
                             screen must show this code:"
                        )
                    } else if pairing.for_phone {
                        format!("The phone is {from}. Both screens show a code:")
                    } else {
                        format!("The other computer is {from}. Both screens show a code:")
                    }))
                    .child(
                        div()
                            .py(px(6.))
                            .text_center()
                            .font_family(TITLE_FONT)
                            .text_size(PAGE_TITLE_SIZE)
                            .child(SharedString::from(code.clone())),
                    );
                if *answered {
                    content = content.child(
                        small(if pairing.for_phone {
                            "Waiting for the phone."
                        } else {
                            "Waiting for the other computer: say there whether it is the same."
                        })
                        .text_color(colors.dim)
                        .ours(),
                    );
                } else {
                    if self.anywhere_is_to_be_asked() {
                        content = content.child(
                            div()
                                .id("pairing-anywhere")
                                .named(&self.drawn, || "pairing-anywhere".to_owned())
                                .flex()
                                .gap(px(10.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(pairing) = this.others.pairing.as_mut() {
                                        pairing.anywhere = !pairing.anywhere;
                                        cx.notify();
                                    }
                                }))
                                .child(tick_box(pairing.anywhere, look))
                                .child(
                                    div()
                                        .flex_grow(1.)
                                        .min_w_0()
                                        .child(said("Reach each other from anywhere".to_owned()))
                                        .child(
                                            small(WHAT_A_RELAY_IS).text_color(colors.dim).ours(),
                                        ),
                                ),
                        );
                    }
                    let (asks, no) = if pairing.request.is_some() {
                        ("Refuse if you are not pairing it right now.", "Refuse")
                    } else {
                        ("Is it the same on both?", "Not the same")
                    };
                    content = content.child(said(asks.to_owned()));
                    buttons = buttons
                        .child(
                            button("code-differs", no, false, look)
                                .named(&self.drawn, || "code-differs".to_owned())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.answer_pairing(false, window, cx);
                                })),
                        )
                        .child(
                            button("code-same", "Same code", true, look)
                                .named(&self.drawn, || "code-same".to_owned())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.answer_pairing(true, window, cx);
                                })),
                        );
                }
            }
            Step::Paired(name) => {
                content = content.child(said(format!("Paired with {name}.")));
                buttons = buttons.child(cancel("Close"));
            }
            Step::NotPaired { why, help } => {
                // What can be done has commands in it: in letters as they are
                // typed, not in the capitals of the other words.
                content = content
                    .child(said(format!("Not paired: {why}.")).text_color(colors.failed))
                    .children(
                        help.as_ref()
                            .map(|help| small(format!("{help}.")).text_color(colors.dim)),
                    );
                buttons = buttons.child(cancel("Close"));
            }
        }
        div()
            .id("pairing")
            .named(&self.drawn, || "pairing".to_owned())
            .mt(px(6.))
            .p(px(14.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.line)
            .bg(colors.raised)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(content)
            .child(buttons)
            .into_any_element()
    }
}

impl Step {
    fn of(news: PairingNews) -> Self {
        match news {
            PairingNews::Waiting { line, .. } => Self::Waiting { line },
            PairingNews::Code { code, from } => Self::Code {
                code,
                from,
                answered: false,
            },
            PairingNews::Paired { name, .. } => Self::Paired(name),
            PairingNews::Ended { why, help } => Self::NotPaired { why, help },
        }
    }
}

/// Whether the others see this computer, in the words of the page; nothing
/// when the link does not say, or no port could be bound, which is said
/// above.
fn how_seen(link: &LinkStatus) -> Option<String> {
    if !link.wants_to_accept {
        return Some(
            "Closed, this computer is not seen by the others. It can still ask them.".to_owned(),
        );
    }
    if link.spent {
        return Some(
            "Several requests ended without a yes: the others no longer see this computer, until \
             this page is opened again."
                .to_owned(),
        );
    }
    let name = link.name.as_deref().unwrap_or("computer");
    link.seen.then(|| {
        format!("The others see this computer as {name}, for as long as this page is shown.")
    })
}

/// What reaching the others from anywhere does, or why it does not now.
fn anywhere_in_words(link: &LinkStatus) -> String {
    match (link.anywhere, &link.relay) {
        (Anywhere::Said(false), _) => {
            "Only on the network they share. No relay is contacted.".to_owned()
        }
        (Anywhere::Said(true), _) if link.offline => {
            "Not while this computer is offline: no relay is contacted.".to_owned()
        }
        (Anywhere::Said(true), _) if !link.wants_to_accept => {
            "Not while this computer is closed: no relay is contacted.".to_owned()
        }
        (Anywhere::Said(true), Some(relay)) => {
            format!("Directly when they can, else through a relay. This one is at {relay}.")
        }
        // Nothing to say of a relay while no computer is paired.
        (Anywhere::Said(true), None) if !link.computers.is_empty() => {
            "Directly when they can, else through a relay. This one is at none for now.".to_owned()
        }
        _ => WHAT_A_RELAY_IS.to_owned(),
    }
}

/// The code a phone reads, black on white in every theme: a camera reads
/// light on dark badly.
fn phone_code(code: QrCode) -> impl IntoElement {
    let all = code.side() + 2 * QrCode::MARGIN;
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            window.paint_quad(fill(bounds, gpui::white()).corner_radii(px(6.)));
            // On whole pixels, so that no line is seen between two squares.
            let scale = window.scale_factor();
            let on_screen = |units: usize| {
                let at = bounds.size.width.as_f32() * scale * units as f32 / all as f32;
                gpui::px(at.round() / scale)
            };
            let origin = bounds
                .origin
                .map(|at| gpui::px((at.as_f32() * scale).round() / scale));
            for y in 0..code.side() {
                for x in (0..code.side()).filter(|x| code.is_dark(*x, y)) {
                    let (left, top) = (x + QrCode::MARGIN, y + QrCode::MARGIN);
                    let square = Bounds::from_corners(
                        origin + point(on_screen(left), on_screen(top)),
                        origin + point(on_screen(left + 1), on_screen(top + 1)),
                    );
                    window.paint_quad(fill(square, gpui::black()));
                }
            }
        },
    )
    .flex_shrink_0()
    .size(px(260.))
}

/// How a paired computer is, in a few words.
fn computer_in_words(other: &Other, offline: bool) -> String {
    if other.status.disconnected {
        return "Disconnected here".to_owned();
    }
    if offline {
        return "Offline".to_owned();
    }
    if other.status.is_connected() && !other.hung_up() {
        return match other.status.through_relay {
            Some(true) => "Connected through a relay",
            Some(false) => "Connected directly",
            None => "Connected",
        }
        .to_owned();
    }
    let why = other.status.refused.as_deref().or(other.trouble.as_deref());
    match why {
        Some(why) => {
            let mut words = why.to_owned();
            if let Some(first) = words.get(..1) {
                let upper = first.to_uppercase();
                words.replace_range(..1, &upper);
            }
            words
        }
        None => "Not connected".to_owned(),
    }
}

/// Which Gypaete a paired computer has, or had when it last answered, and
/// what it means when it is not the version of this one, which is said too.
/// `None` while it was not reached since the window opened.
pub(crate) fn version_in_words(other: &Other, here: &Release) -> Option<(String, bool)> {
    let there = other.release()?;
    let mut words = if other.answers() {
        format!("Gypaete {there}")
    } else {
        format!("Last seen with Gypaete {there}")
    };
    let differs = there.version != here.version;
    if let Some(beside) = there.beside(here) {
        words.push_str(", ");
        words.push_str(&beside);
    }
    Some((words, differs))
}

/// A group of the page: a title, and a box where each thing is a line, as
/// in the settings.
fn group(title: String, lines: Vec<AnyElement>, look: Look) -> Div {
    let colors = look.colors;
    let lines = lines.into_iter().enumerate().map(|(index, line)| {
        div()
            .when(index > 0, |line| {
                line.border_t_1().border_color(colors.line)
            })
            .child(line)
    });
    titled(title).child(
        div()
            .mt(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.line)
            .bg(colors.raised)
            .children(lines),
    )
}

/// The title of a part of the page, over what is in it.
fn titled(title: String) -> Div {
    div().flex().flex_col().gap(px(6.)).child(
        div()
            .font_family(TITLE_FONT)
            .text_size(SECTION_TITLE_SIZE)
            .child(SharedString::from(title)),
    )
}

/// A line of the page: what it is and, under it, what it does. What
/// chooses comes after.
fn line(name: impl Into<SharedString>, does: &str, look: Look) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(6.))
        .px(px(14.))
        .py(px(9.))
        .child(
            div()
                .flex_grow(1.)
                .flex_basis(px(150.))
                .min_w_0()
                .child(div().ours().child(name.into()))
                .when(!does.is_empty(), |words| {
                    words.child(small(does.to_owned()).text_color(look.colors.dim).ours())
                }),
        )
}

/// What chooses, at the end of a line.
fn chooses() -> Div {
    div()
        .flex_shrink_0()
        .ml_auto()
        .flex()
        .items_center()
        .gap(px(8.))
}

/// What this computer is to the others (ADR 0062): one of three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Presence {
    Open,
    Closed,
    Offline,
}

impl Presence {
    const ALL: [Self; 3] = [Self::Open, Self::Closed, Self::Offline];

    fn of(link: &gypaete_client::LinkStatus) -> Self {
        if link.offline {
            Self::Offline
        } else if link.wants_to_accept {
            Self::Open
        } else {
            Self::Closed
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::Offline => "Offline",
        }
    }

    /// What it does, in the words of the page.
    fn does(self) -> &'static str {
        match self {
            Self::Open => "The paired computers come in, and this one reaches them.",
            Self::Closed => "None comes in. This one still reaches them.",
            Self::Offline => "No connection either way, and nothing is sent on the network.",
        }
    }
}
