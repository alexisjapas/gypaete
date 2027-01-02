//! What the user is told through the system, and what the icon of the
//! notification area knows of this window and asks of it (ADR 0045).

use std::rc::Weak;

use gpui::{Context, SystemNotification, Window};
use gypaete_client::{self as client, Question, SessionId, WindowRequest, WindowSocket};

use super::Workspace;
use crate::computers::bare;
use crate::places::Place;
use crate::status::{self, About, Notice};

impl Workspace {
    /// Tells the user through the system, for when the session is not what
    /// they are looking at. The icon of the notification area does it, for
    /// every window and without any; without the icon it is for the window
    /// (ADR 0045).
    pub(super) fn tell_of_session(
        &mut self,
        notice: client::Notice,
        place: &Place,
        cx: &mut Context<Self>,
    ) {
        if self
            .socket
            .upgrade()
            .is_some_and(|socket| socket.leaves_to_the_icon(&notice.session, &notice.subject))
        {
            return;
        }
        let asks = self.session(&notice.session).is_some_and(|session| {
            client::waits_for_an_answer(session, &self.questions.list.questions)
        });
        let notice = if asks { notice.but_waits() } else { notice };
        // The notice says by itself which computer it is of.
        let repository = bare(&place.repository);
        let label = client::place_label(repository, &place.worktree, self.worktree(place));
        let notice = Notice {
            title: notice.title(&label),
            about: About::Session(notice.session),
            body: notice.body,
        };
        self.tell(notice, cx);
    }

    /// Tells the user through the system. What is not about a session, only
    /// the window tells.
    pub(super) fn tell(&mut self, notice: Notice, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.notices.push(notice.clone());
        cx.show_system_notification(SystemNotification {
            tag: notice.about.tag().into(),
            title: notice.title.into(),
            body: notice.body.into(),
            actions: Vec::new(),
        });
    }

    /// The session the user is looking at: the one that has the keys, on the
    /// screen of the window they work in.
    pub(super) fn looks_at(&self, window: &Window) -> Option<&SessionId> {
        if !window.is_window_active() {
            None
        } else if self.is_covered() {
            // The page of a project has the conversation of one.
            self.talked_to()
        } else {
            self.selected()
        }
    }

    /// Tells the icon of the notification area what is looked at, if it
    /// changed: it says nothing of that session, nor of what is asked in
    /// those whose questions the user is shown.
    pub(crate) fn say_what_is_looked_at(&self, window: &Window) {
        if let Some(socket) = self.socket.upgrade() {
            socket.shows_questions_of(&self.shows_questions_of(window));
            socket.looks_at(self.looks_at(window));
        }
    }

    /// The icon can know of this window, from here on.
    pub(crate) fn is_known_by(&mut self, socket: Weak<WindowSocket>, window: &Window) {
        self.socket = socket;
        self.say_what_is_looked_at(window);
    }

    /// The icon of the notification area asks something of this window.
    pub(crate) fn asked(
        &mut self,
        request: WindowRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            // As its own button does. What it shows is kept for the next.
            WindowRequest::Hide => window.remove_window(),
            WindowRequest::Show(session) => {
                if let Some(session) = session {
                    self.select(session.clone(), window, cx);
                    self.open_question_of(&session, window, cx);
                    self.await_session(session, window, cx);
                }
                window.activate_window();
            }
        }
    }

    /// The user answered a notification: they want to see that session.
    pub(crate) fn notification_clicked(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = match status::about_of_tag(tag) {
            Some(About::Session(session)) => session,
            Some(About::Merge(repository)) => {
                self.select_place(self.place_of_merge(&repository), window, cx);
                window.activate_window();
                return;
            }
            Some(About::Push(repository)) => {
                self.select_place(Place::new(&repository, ""), window, cx);
                window.activate_window();
                return;
            }
            Some(About::Project(repository)) => {
                self.open_project(&repository, window, cx);
                window.activate_window();
                return;
            }
            None => return,
        };
        let asks = |question: &Question| question.session.as_ref() == Some(&session);
        if self.session(&session).is_some() || self.open_questions_where(asks) > 0 {
            self.select(session.clone(), window, cx);
            self.open_question_of(&session, window, cx);
            window.activate_window();
        }
    }
}
