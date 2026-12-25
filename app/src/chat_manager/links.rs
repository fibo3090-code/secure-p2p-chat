//! One session per person, and getting it back: which of two sessions with the
//! same peer survives, folding duplicate conversations together, and dialling
//! again after a connection was lost.

use super::*;
use std::time::Instant;

/// Two sessions with the same peer, one dialled from each side, this close
/// together are both of us dialling at once, not a peer coming back.
const CROSSED_DIAL_WINDOW: Duration = Duration::from_secs(15);

/// Delays between attempts to get a lost connection back.
const RECONNECT_STEPS: [u64; 6] = [2, 5, 10, 20, 40, 60];

/// About an hour of trying; after that the peer is away, not cut off, and the
/// conversation keeps its Reconnect button.
const MAX_RECONNECT_ATTEMPTS: u32 = 65;

/// The same limit in time, for the one attempt that does not end by itself:
/// waiting at a relay for the peer to come back.
const RECONNECT_WINDOW: Duration = Duration::from_secs(3600);

/// What is known about a session besides its channels.
#[derive(Default)]
pub(super) struct SessionMeta {
    /// We dialled it.
    pub outgoing: bool,
    /// Its connection is open (an outgoing one starts out dialling).
    pub connected: bool,
    /// The key the peer proved it holds, and when.
    pub proved: Option<(String, Instant)>,
    /// The rendezvous it goes through, to use again if it is lost.
    pub relay: Option<Rendezvous>,
    /// Dialled by the app to get a lost connection back: a failure is not news.
    pub automatic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Rendezvous {
    pub server: String,
    pub token: String,
    /// This side registers the code; the other joins it.
    pub hosting: bool,
}

/// How to reach a lost peer again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Contact(Uuid),
    Address,
    Relay(Rendezvous),
}

/// A conversation whose connection was lost and is being dialled again.
pub(super) struct LostLink {
    route: Route,
    attempts: u32,
    due: Instant,
    /// When the app gives up, whatever is running.
    until: Instant,
    /// The session of the attempt that is running.
    trying: Option<Uuid>,
}

impl ChatManager {
    pub(super) fn meta_mut(&mut self, session_id: Uuid) -> &mut SessionMeta {
        self.session_meta.entry(session_id).or_default()
    }

    pub(super) fn is_automatic(&self, session_id: Uuid) -> bool {
        self.session_meta
            .get(&session_id)
            .is_some_and(|m| m.automatic)
    }

    /// An attempt the app makes on its own that has not succeeded yet: its
    /// errors are expected and say nothing new.
    pub(super) fn is_quiet_attempt(&self, session_id: Uuid) -> bool {
        self.is_automatic(session_id) && !self.ready_sessions.contains(&session_id)
    }

    /// Other live sessions with the peer that just proved it holds
    /// `fingerprint`: proved by the same key, or still being dialled for a
    /// conversation that holds it.
    fn other_sessions_with(&self, fingerprint: &str, session_id: Uuid) -> Vec<Uuid> {
        self.sessions
            .keys()
            .copied()
            .filter(|s| *s != session_id)
            .filter(|s| {
                let meta = self.session_meta.get(s);
                if let Some((key, _)) = meta.and_then(|m| m.proved.as_ref()) {
                    return key.eq_ignore_ascii_case(fingerprint);
                }
                self.chats.get(&self.chat_for_session(*s)).is_some_and(|c| {
                    !c.is_host_placeholder
                        && c.peer_fingerprint
                            .as_deref()
                            .is_some_and(|k| k.eq_ignore_ascii_case(fingerprint))
                })
            })
            .collect()
    }

    /// The peer behind `session_id` proved its key. Keep one session with it:
    /// this returns the conversations the others served (now free for this one)
    /// or `None` when it is this session that has to go.
    ///
    /// Normally the newest wins: a peer that connects again has lost the old
    /// connection, whether or not our side has noticed. When both sides
    /// dialled at once there are two good sessions and each side must drop the
    /// *same* one, so the one dialled by the lower fingerprint stays.
    pub(super) fn keep_one_session(
        &mut self,
        session_id: Uuid,
        fingerprint: &str,
    ) -> Option<Vec<Uuid>> {
        // A blocked peer gets no say in which session lives: the caller goes
        // on to refuse this one.
        if self.is_fingerprint_blocked(fingerprint) {
            return Some(Vec::new());
        }
        let outgoing = {
            let meta = self.meta_mut(session_id);
            meta.connected = true;
            meta.proved = Some((fingerprint.to_string(), Instant::now()));
            meta.outgoing
        };
        let others = self.other_sessions_with(fingerprint, session_id);
        let ours_stays = self
            .my_fingerprint
            .as_ref()
            .map(|me| me.to_lowercase() < fingerprint.to_lowercase());
        for other in &others {
            let crossed = self.session_meta.get(other).is_some_and(|m| {
                m.outgoing != outgoing
                    && match &m.proved {
                        Some((_, at)) => at.elapsed() < CROSSED_DIAL_WINDOW,
                        None => m.connected,
                    }
            });
            if crossed && ours_stays.is_some_and(|stays| stays != outgoing) {
                tracing::info!(%session_id, kept = %other, "both sides dialled at once; keeping the other session");
                return None;
            }
        }
        let mut freed = Vec::new();
        for other in others {
            tracing::info!(replaced = %other, by = %session_id, "the peer has a newer session");
            freed.push(self.replace_session(other));
        }
        Some(freed)
    }

    /// End a session another one takes over from, without telling the user of
    /// a loss: nothing is lost, and what it had not delivered goes out on the
    /// next one. Returns the conversation it served.
    fn replace_session(&mut self, session_id: Uuid) -> Uuid {
        let chat_id = self.chat_for_session(session_id);
        self.requeue_unacknowledged(session_id);
        self.fail_pending_file_sends(session_id, "connection lost");
        self.fail_incoming_transfers(session_id, "connection lost");
        self.teardown_session(session_id);
        self.chat_id_mapping.retain(|_, s| *s != session_id);
        chat_id
    }

    /// Whether the peer of `session_id` is still reached by another session
    /// that has got at least as far as proving its key.
    pub(super) fn reached_otherwise(&self, session_id: Uuid) -> bool {
        let Some((key, _)) = self
            .session_meta
            .get(&session_id)
            .and_then(|m| m.proved.as_ref())
        else {
            return false;
        };
        self.session_meta.iter().any(|(id, m)| {
            *id != session_id
                && self.sessions.contains_key(id)
                && m.proved
                    .as_ref()
                    .is_some_and(|(k, _)| k.eq_ignore_ascii_case(key))
        })
    }

    /// Fold conversations with the same person into one, as they are loaded:
    /// older versions opened a second one when a peer came back before the
    /// lost connection had been noticed, and nothing ever joined them again.
    /// No message is dropped.
    pub(crate) fn merge_duplicate_conversations(&mut self) {
        let mut by_key: HashMap<String, Vec<Uuid>> = HashMap::new();
        for c in self.chats.values() {
            if c.kind == ChatKind::Dm && !c.is_host_placeholder {
                if let Some(key) = &c.peer_fingerprint {
                    by_key.entry(key.to_lowercase()).or_default().push(c.id);
                }
            }
        }
        for mut ids in by_key.into_values().filter(|ids| ids.len() > 1) {
            // Kept: the one a contact points to, then the fullest, then the
            // oldest — the one the user knows.
            ids.sort_by_key(|id| {
                let c = &self.chats[id];
                let linked = self.contact_to_chat.values().any(|v| v == id);
                (
                    std::cmp::Reverse((linked, c.title_is_custom, c.messages.len())),
                    c.created_at,
                    *id,
                )
            });
            let keep = ids[0];
            for id in &ids[1..] {
                let Some(extra) = self.chats.remove(id) else {
                    continue;
                };
                tracing::info!(kept = %keep, folded = %id, messages = extra.messages.len(), "folded a duplicate conversation");
                if let Some(chat) = self.chats.get_mut(&keep) {
                    fold(chat, extra);
                }
                for chat in self.contact_to_chat.values_mut() {
                    if *chat == *id {
                        *chat = keep;
                    }
                }
            }
        }
    }

    /// The connection of `session_id`, which was verified, is lost: remember
    /// how to get it back. A conversation with no route (the peer called us)
    /// waits for the peer, who has one.
    pub(super) fn remember_lost_link(&mut self, session_id: Uuid) {
        let chat_id = self.chat_for_session(session_id);
        let Some(chat) = self.chats.get(&chat_id) else {
            return;
        };
        let Some(key) = &chat.peer_fingerprint else {
            return;
        };
        if self.is_fingerprint_blocked(key) {
            return;
        }
        let relay = self
            .session_meta
            .get(&session_id)
            .and_then(|m| m.relay.clone());
        let contact = self
            .contact_for_chat(chat_id)
            .filter(|c| {
                !c.candidate_addresses().is_empty()
                    || (c.relay_server.is_some() && c.relay_token.is_some())
            })
            .map(|c| c.id);
        let route = match (relay, contact, &chat.dial_address) {
            // The rendezvous that worked a moment ago, both sides return to.
            (Some(relay), _, _) => Route::Relay(relay),
            (None, Some(contact), _) => Route::Contact(contact),
            (None, None, Some(_)) => Route::Address,
            (None, None, None) => return,
        };
        self.lost_links.insert(
            chat_id,
            LostLink {
                route,
                attempts: 0,
                due: Instant::now() + Duration::from_secs(RECONNECT_STEPS[0]),
                until: Instant::now() + RECONNECT_WINDOW,
                trying: None,
            },
        );
    }

    /// An automatic attempt ended without a session: wait longer, or stop.
    pub(super) fn automatic_attempt_failed(&mut self, session_id: Uuid) {
        self.lost_links.retain(|chat, link| {
            if link.trying != Some(session_id) {
                return true;
            }
            link.trying = None;
            link.attempts += 1;
            let step = (link.attempts as usize).min(RECONNECT_STEPS.len() - 1);
            link.due = Instant::now() + Duration::from_secs(RECONNECT_STEPS[step]);
            let go_on = link.attempts < MAX_RECONNECT_ATTEMPTS;
            if !go_on {
                tracing::info!(%chat, "stopped trying to reconnect");
            }
            go_on
        });
    }

    /// The conversation is connected again, or must not be dialled any more.
    pub(super) fn forget_lost_link(&mut self, chat_id: Uuid) {
        let Some(link) = self.lost_links.remove(&chat_id) else {
            return;
        };
        // A rendezvous still waiting for this peer has nobody left to wait for.
        if let Some(session) = link.trying {
            if self
                .chats
                .get(&session)
                .is_some_and(|c| c.is_host_placeholder)
            {
                self.remove_host_placeholder(session);
            }
        }
    }

    /// Whether `session_id` waits, on the app's own initiative, for one lost
    /// peer and someone holding another key came instead. Whoever has the relay
    /// code can do that, and nobody asked for a first contact.
    pub(super) fn is_uninvited(&self, session_id: Uuid, fingerprint: &str) -> bool {
        self.is_automatic(session_id)
            && self
                .lost_links
                .iter()
                .find(|(_, l)| l.trying == Some(session_id))
                .and_then(|(chat, _)| self.chats.get(chat)?.peer_fingerprint.as_deref())
                .is_some_and(|key| !key.eq_ignore_ascii_case(fingerprint))
    }

    #[cfg(test)]
    pub(super) fn end_reconnect_window_for_test(&mut self) {
        for link in self.lost_links.values_mut() {
            link.until = Instant::now();
        }
    }

    /// Whether [`Self::reconnect_lost`] has anything to do now. Cheap, so a
    /// shell can ask on every turn before fetching the private key.
    pub fn reconnect_due(&self) -> bool {
        let now = Instant::now();
        self.lost_links
            .values()
            .any(|l| l.until <= now || (l.trying.is_none() && l.due <= now))
    }

    /// Whether the app is trying to get this conversation's connection back.
    pub fn is_reconnecting(&self, chat_id: &Uuid) -> bool {
        self.lost_links.contains_key(chat_id) && !self.is_ready(chat_id)
    }

    /// Dial again the conversations whose connection was lost, when their next
    /// attempt is due. Never the first contact with anyone: each one had a
    /// verified session, and the handshake checks the key again.
    pub async fn reconnect_lost(&mut self, privkey: &RsaPrivateKey) {
        let now = Instant::now();
        let over: Vec<Uuid> = self
            .lost_links
            .iter()
            .filter(|(_, l)| l.until <= now)
            .map(|(id, _)| *id)
            .collect();
        for chat_id in over {
            tracing::info!(chat = %chat_id, "stopped trying to reconnect");
            self.forget_lost_link(chat_id);
        }
        let due: Vec<(Uuid, Route)> = self
            .lost_links
            .iter()
            .filter(|(_, l)| l.trying.is_none() && l.due <= now)
            .map(|(id, l)| (*id, l.route.clone()))
            .collect();
        for (chat_id, route) in due {
            let blocked = self
                .chats
                .get(&chat_id)
                .map(|c| {
                    c.peer_fingerprint
                        .as_deref()
                        .is_none_or(|k| self.is_fingerprint_blocked(k))
                })
                .unwrap_or(true);
            if blocked || self.is_ready(&chat_id) {
                self.lost_links.remove(&chat_id);
                continue;
            }
            // The user is already dialling, or the peer is at the door.
            if self.is_connected(&chat_id) {
                continue;
            }
            // Progress notices of an attempt nobody asked for are noise.
            let notices = self.toasts.len();
            let attempt = match route {
                Route::Contact(contact) => {
                    self.connect_to_contact(contact, Some(chat_id), privkey)
                        .await
                }
                Route::Address => self.redial(chat_id, privkey.clone()).await,
                Route::Relay(Rendezvous {
                    server,
                    token,
                    hosting: false,
                }) => {
                    self.connect_via_relay(&server, &token, Some(chat_id), privkey.clone())
                        .await
                }
                Route::Relay(Rendezvous { server, token, .. }) => {
                    let was_hosting = self.is_hosting;
                    let started = self
                        .start_host_via_relay(&server, Some(token), privkey.clone())
                        .await;
                    self.is_hosting = was_hosting;
                    started.map(|(session, _)| session)
                }
            };
            self.toasts.truncate(notices);
            match attempt {
                Ok(session) => {
                    self.meta_mut(session).automatic = true;
                    if let Some(link) = self.lost_links.get_mut(&chat_id) {
                        link.trying = Some(session);
                    }
                }
                Err(e) => {
                    tracing::info!(%chat_id, "reconnect attempt not started: {e}");
                    let marker = Uuid::new_v4();
                    if let Some(link) = self.lost_links.get_mut(&chat_id) {
                        link.trying = Some(marker);
                    }
                    self.automatic_attempt_failed(marker);
                }
            }
        }
    }
}

/// Add everything `extra` holds to `chat`, in the order it was written.
fn fold(chat: &mut Chat, mut extra: Chat) {
    // Seen or not travels with each message; `read_count` is only a position.
    let unread: std::collections::HashSet<Uuid> = [&*chat, &extra]
        .into_iter()
        .flat_map(|c| c.messages.iter().skip(c.read_count))
        .filter(|m| !m.from_me)
        .map(|m| m.id)
        .collect();
    chat.messages.append(&mut extra.messages);
    chat.messages.sort_by_key(|m| m.timestamp);
    chat.read_count = chat
        .messages
        .iter()
        .position(|m| unread.contains(&m.id))
        .unwrap_or(chat.messages.len());
    chat.held_offers.append(&mut extra.held_offers);
    chat.peer_sends_receipts |= extra.peer_sends_receipts;
    // One comparison of the safety code settles the key for both.
    chat.key_unconfirmed &= extra.key_unconfirmed;
    chat.created_at = chat.created_at.min(extra.created_at);
    chat.dial_address = chat.dial_address.take().or(extra.dial_address);
    chat.peer_name = chat.peer_name.take().or(extra.peer_name);
    for p in extra.participants {
        if !chat.participants.contains(&p) {
            chat.participants.push(p);
        }
    }
}
