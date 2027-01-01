//! The clients attached to sessions, and what they ask of their terminals.

use std::collections::VecDeque;

use gypaete_proto::{
    ConversationReply, ConversationRequest, ErrorCode, HostRequest, ReadLines, ServerReply,
    SessionId,
};

use super::{Registry, Request, Subscription};

impl Registry {
    /// The subscription of a client to a session it is attached to.
    pub(super) fn subscription(&self, client: u64, session: &SessionId) -> Option<u64> {
        self.clients.get(&client)?.attached.get(session).copied()
    }

    pub(super) fn attach(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let Some(client) = self.clients.get_mut(&request.client) else {
            return;
        };
        // Attaching again starts over: the next frame will be a whole screen.
        let subscription = self.next_subscription;
        self.next_subscription += 1;
        let previous = client.attached.insert(id.clone(), subscription);
        session.subscriptions.insert(
            subscription,
            Subscription {
                client: request.client,
                waiting: None,
                reading: VecDeque::new(),
                talking: Vec::new(),
            },
        );
        let info = session.info.clone();
        if let Some(previous) = previous {
            self.unsubscribe(id, previous);
        }
        self.reply(request, ServerReply::Session(Box::new(info)));
    }

    pub(super) fn detach(&mut self, client: u64, id: &SessionId) {
        let subscription = self
            .clients
            .get_mut(&client)
            .and_then(|client| client.attached.remove(id));
        if let Some(subscription) = subscription {
            self.unsubscribe(id, subscription);
        }
    }

    /// Forgets a subscription, at the host too. The requests that were
    /// waiting on it will not be answered by the host: they are answered
    /// here.
    pub(super) fn unsubscribe(&mut self, id: &SessionId, subscription: u64) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let removed = session.subscriptions.remove(&subscription);
        self.send_to_host(id, HostRequest::Unsubscribe { subscription });
        for request in removed.iter().flat_map(Subscription::unanswered) {
            self.fail(
                request,
                ErrorCode::Invalid,
                "no longer attached to the session",
            );
        }
    }

    /// Asks the host for the text of lines, for a client that is attached
    /// to the session.
    pub(super) fn read_lines(&mut self, request: Request, id: &SessionId, read: ReadLines) {
        let subscription = self.subscription(request.client, id);
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };
        state.reading.push_back(request.id);
        self.send_to_host(id, HostRequest::ReadLines { subscription, read });
    }

    /// Passes on to the host what a client that is attached to a session asks
    /// of its conversation (ADR 0072).
    pub(super) fn converse(
        &mut self,
        request: Request,
        id: &SessionId,
        asked: ConversationRequest,
    ) {
        let subscription = self.subscription(request.client, id);
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        if !session.info.conversation {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("the agent of session {id} runs in its terminal"),
            );
            return;
        }
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };
        state.talking.push(request.id);
        self.send_to_host(
            id,
            HostRequest::Conversation {
                subscription,
                // What a client numbers its requests with is never 0.
                ticket: request.id,
                request: asked,
            },
        );
    }

    /// Passes on to a client what the host answers.
    pub(super) fn conversed(
        &mut self,
        id: &SessionId,
        subscription: u64,
        ticket: u64,
        reply: ConversationReply,
    ) {
        let Some(state) = self
            .sessions
            .get_mut(id)
            .and_then(|session| session.subscriptions.get_mut(&subscription))
        else {
            return;
        };
        let Some(index) = state.talking.iter().position(|asked| *asked == ticket) else {
            return;
        };
        state.talking.swap_remove(index);
        let request = Request {
            client: state.client,
            id: ticket,
        };
        self.reply(request, ServerReply::Conversation(reply));
    }

    pub(super) fn next_frame(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let subscription = self
            .clients
            .get(&request.client)
            .and_then(|client| client.attached.get(id).copied());
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };

        // One request at a time: a second one takes the place of the first.
        let replaced = state.waiting.replace(request.id);
        self.send_to_host(id, HostRequest::NextFrame { subscription });
        if let Some(replaced) = replaced {
            self.fail(
                Request {
                    client: request.client,
                    id: replaced,
                },
                ErrorCode::Invalid,
                "replaced by a newer request for a frame",
            );
        }
    }
}
