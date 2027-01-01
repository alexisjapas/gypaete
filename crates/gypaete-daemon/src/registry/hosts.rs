//! What the hosts of the sessions are told, and what they say.

use gypaete_proto::{HostMessage, HostRequest, ServerEvent, ServerMessage, ServerReply, SessionId};

use super::{Registry, Request, described};

impl Registry {
    pub(super) fn send_to_host(&mut self, id: &SessionId, request: HostRequest) {
        if let Some(session) = self.sessions.get(id)
            && !session.host.send(request)
        {
            self.lost_sessions.push(id.clone());
        }
    }

    pub(super) fn handle_host(&mut self, id: &SessionId, message: HostMessage) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        match message {
            HostMessage::Info(info) => {
                // A host speaks for its own session and no other.
                if info.id != *id {
                    return;
                }
                let mut info = described(
                    *info,
                    &session.host.build,
                    &self.build,
                    self.records.get(id),
                );
                info.proposals = self.proposals.of(id);
                info.handovers = self.handovers.of(id);
                info.review = self.reviews.of(id);
                session.info = info.clone();
                // A shell or an agent that was left takes its session along:
                // that it is gone is all there is to tell.
                if self.close_if_left(id) {
                    return;
                }
                let Some(session) = self.sessions.get(id) else {
                    return;
                };
                let attached = session.attached();
                self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
            }
            HostMessage::Frame {
                subscription,
                frame,
            } => {
                self.messages.frame(id, subscription, &frame);
                let waiting = session
                    .subscriptions
                    .get_mut(&subscription)
                    .and_then(|state| Some((state.client, state.waiting.take()?)));
                if let Some((client, request)) = waiting {
                    self.reply(
                        Request {
                            client,
                            id: request,
                        },
                        ServerReply::Frame(frame),
                    );
                } else {
                    self.frame_of_tests(id, subscription, &frame);
                }
            }
            HostMessage::Lines {
                subscription,
                lines,
            } => {
                let reading = session
                    .subscriptions
                    .get_mut(&subscription)
                    .and_then(|state| Some((state.client, state.reading.pop_front()?)));
                if let Some((client, id)) = reading {
                    self.reply(Request { client, id }, ServerReply::Lines(lines));
                } else {
                    self.lines_of_tests(subscription, &lines);
                }
            }
            HostMessage::Bell => self.tell_attached(id, ServerEvent::Bell),
            HostMessage::ClipboardStore(text) => {
                self.tell_attached(id, |session| ServerEvent::ClipboardStore {
                    session,
                    text: text.clone(),
                });
            }
            HostMessage::Conversation {
                subscription,
                ticket,
                reply,
            } => self.conversed(id, subscription, ticket, reply),
            HostMessage::Usage(usage) => {
                if session.info.agent == usage.agent {
                    self.note_usage(id, usage);
                }
            }
            // From a newer host: nothing this version can do with it.
            HostMessage::Unknown => {}
        }
    }

    /// Tells the clients attached to a session.
    fn tell_attached(&mut self, id: &SessionId, event: impl Fn(SessionId) -> ServerEvent) {
        let Some(session) = self.sessions.get(id) else {
            return;
        };
        for client in session.attached() {
            self.send_to_client(client, ServerMessage::Event(event(id.clone())));
        }
    }
}
