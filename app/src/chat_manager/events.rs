//! Session-event pump: reacting to everything the network layer reports
//! (messages, files, TOFU, lifecycle).

use super::*;

impl ChatManager {
    /// Feed one session event straight in, as the poll would. Lets the TUI's
    /// own tests drive a held file offer without standing up a peer.
    #[cfg(any(test, feature = "test-support"))]
    pub fn inject_session_event_for_test(&mut self, chat_id: Uuid, event: SessionEvent) {
        self.handle_session_event(chat_id, event);
    }

    /// Poll and process all pending session events
    pub fn poll_session_events(&mut self) {
        self.drain_finalized();
        self.release_saved_receipts();
        self.cleanup_stale_incoming_text_messages();
        self.sync_outgoing_transfer_progress();
        self.sync_incoming_spools();
        self.poll_upnp_result();
        let chat_ids: Vec<Uuid> = self.session_events.keys().copied().collect();
        tracing::trace!(tracked_sessions = %chat_ids.len(), "Polling session events");

        for chat_id in chat_ids {
            let mut events = Vec::new();
            if let Some(rx_mutex) = self.session_events.get(&chat_id) {
                if let Ok(mut rx) = rx_mutex.try_lock() {
                    while let Ok(event) = rx.try_recv() {
                        events.push(event);
                    }
                }
            }

            tracing::trace!(chat_id = %chat_id, events = %events.len(), "Processing session events for chat");
            for event in events {
                // Another session with the same peer may just have replaced
                // this one; what it still reported is about a dead session.
                if !self.session_events.contains_key(&chat_id) {
                    break;
                }
                self.handle_session_event(chat_id, event);
            }
        }
    }

    /// Register a sent message as awaiting the peer's receipt. Bounded: a peer
    /// predating `Ack` never acknowledges, so a full backlog is simply dropped.
    pub(super) fn register_awaiting_ack(
        &mut self,
        session_id: Uuid,
        seq: u64,
        chat_id: Uuid,
        message_id: Uuid,
    ) {
        const MAX_AWAITING_ACK: usize = 2048;
        if self.awaiting_ack.len() >= MAX_AWAITING_ACK {
            tracing::info!("awaiting_ack backlog full (peer not acking); dropping old entries");
            self.awaiting_ack.clear();
        }
        self.awaiting_ack
            .insert((session_id, seq), (chat_id, message_id));
    }

    /// Trust-On-First-Use: let the peer proceed, ask the user, or refuse.
    pub(super) fn handle_tofu_verification(
        &mut self,
        session_id: Uuid,
        fingerprint: &str,
        peer_name: &str,
        sas: &str,
    ) {
        self.handle_tofu_verification_from(session_id, fingerprint, peer_name, sas, None);
    }

    /// [`Self::handle_tofu_verification`] for an incoming connection, which
    /// also knows where the connection came from (`peer_addr`, the listener's
    /// label for it).
    fn handle_tofu_verification_from(
        &mut self,
        session_id: Uuid,
        fingerprint: &str,
        peer_name: &str,
        sas: &str,
        peer_addr: Option<&str>,
    ) {
        // On the host the fingerprint belongs to the incoming conversation.
        let chat_id = self.chat_for_session(session_id);

        if self.is_fingerprint_blocked(fingerprint) {
            tracing::warn!(peer = %peer_name, "Rejected connection from blocked contact");
            // Silently: blocking promised that their attempts are refused
            // without asking, and a toast for each one (plus the refusal and
            // the hang-up that follow) let them keep ringing all the same.
            self.quiet_sessions.insert(session_id);
            self.answer_fingerprint_check(session_id, false);
            return;
        }

        // A saved contact holding exactly this key names the prompt, so
        // "Alice" is not shown as an address or a key prefix. The
        // conversation itself is only retitled once the key is accepted (see
        // `title_conversation_by_contact`): renaming here, before the checks
        // below, put another contact's name on a key-changed warning and kept
        // it after the user rejected the key.
        let contact_name = self.contact_name_for_fingerprint(fingerprint);
        let peer_name = contact_name.as_deref().unwrap_or(peer_name);

        let Some(stored) = self.chats.get(&chat_id).map(|c| c.peer_fingerprint.clone()) else {
            tracing::error!("TOFU check failed: Chat {} not found", chat_id);
            // Answered, or the session would wait out its half-hour prompt
            // timeout with nothing on screen.
            self.answer_fingerprint_check(session_id, false);
            return;
        };
        let prompt = PendingFingerprint {
            fingerprint: fingerprint.to_string(),
            peer_name: peer_name.to_string(),
            sas: sas.to_string(),
            session_id,
            warning: None,
        };

        // Checked before every accepting branch on purpose: neither the
        // auto-trust setting nor the key being trusted in some *other*
        // conversation may wave through a key that contradicts what this
        // conversation, or the invite the user imported, says it should be.
        if let Some(warning) = self.key_contradiction(
            session_id,
            chat_id,
            fingerprint,
            stored.as_deref(),
            peer_addr,
        ) {
            self.prompt_with_warning(chat_id, prompt, warning);
            return;
        }

        match stored {
            Some(_) => {
                tracing::debug!(%chat_id, "Fingerprint matches stored value; proceeding");
                self.title_conversation_by_contact(chat_id, fingerprint);
                self.answer_fingerprint_check(session_id, true);
            }
            // Auto-trust opted in, or a peer already verified elsewhere.
            None if self.config.auto_trust_on_first_use
                || self.fingerprint_known_trusted(fingerprint, chat_id) =>
            {
                tracing::info!(%chat_id, "Fingerprint trusted without a prompt");
                // Verified elsewhere is verification; the auto-trust setting
                // alone is not — nobody compared a code.
                let vouched = self.fingerprint_known_trusted(fingerprint, chat_id);
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.peer_fingerprint = Some(fingerprint.to_string());
                    chat.key_unconfirmed = !vouched;
                }
                self.title_conversation_by_contact(chat_id, fingerprint);
                self.answer_fingerprint_check(session_id, true);
                if vouched {
                    self.promote_contact_verified(chat_id, fingerprint);
                }
            }
            // First use: the user compares the safety code out of band. Keyed by
            // session id (the answer goes to that task) and queued.
            None => {
                tracing::info!(%chat_id, "Trust on first use: requesting user confirmation");
                self.queue_fingerprint_request(prompt);
                let waiting = self.pending_fingerprint_count();
                self.add_toast(
                    ToastLevel::Warning,
                    if waiting > 1 {
                        format!("Fingerprint verification required ({} waiting)", waiting)
                    } else {
                        "Fingerprint verification required".to_string()
                    },
                );
            }
        }
    }

    /// What the key a peer presents contradicts, if anything: this
    /// conversation's stored key, the invite it was dialled from, or the
    /// contact whose address it comes from.
    fn key_contradiction(
        &self,
        session_id: Uuid,
        chat_id: Uuid,
        fingerprint: &str,
        stored: Option<&str>,
        peer_addr: Option<&str>,
    ) -> Option<FingerprintWarning> {
        // Dialled as a contact whose invite named a key: that key is what this
        // session should present. Only a *disagreement* changes anything — a
        // match is no contradiction and takes the ordinary route, because an
        // invite is not verification and its key still gets the SAS prompt.
        let invite_mismatch = self
            .expected_fingerprints
            .get(&session_id)
            .filter(|e| !e.fingerprint.eq_ignore_ascii_case(fingerprint))
            .map(|e| FingerprintWarning::InviteMismatch {
                contact_id: e.contact_id,
                contact_name: e.contact_name.clone(),
                expected: e.fingerprint.clone(),
            });

        // A changed key outranks an invite mismatch when both apply: the
        // conversation's own history is the stronger claim about who this is.
        let key_changed = stored.filter(|known| *known != fingerprint).map(|known| {
            FingerprintWarning::KeyChanged {
                previous: known.to_string(),
                repoints: match &invite_mismatch {
                    Some(FingerprintWarning::InviteMismatch { contact_name, .. }) => {
                        Some(contact_name.clone())
                    }
                    _ => None,
                },
            }
        });
        // Listener side: the only binding there is the key itself, so a
        // contact arriving with another key read as a stranger's first
        // connection. Its source address is the one other thing known.
        let address_mismatch =
            peer_addr.and_then(|addr| self.contact_address_mismatch(addr, fingerprint, chat_id));
        key_changed.or(invite_mismatch).or(address_mismatch)
    }

    /// Ask the user about a key that contradicts what is known, warning first.
    fn prompt_with_warning(
        &mut self,
        chat_id: Uuid,
        prompt: PendingFingerprint,
        warning: FingerprintWarning,
    ) {
        let toast = match &warning {
            FingerprintWarning::KeyChanged { previous, .. } => {
                tracing::warn!(%chat_id, stored = %previous, new = %prompt.fingerprint, "FINGERPRINT MISMATCH");
                "SECURITY WARNING: Peer fingerprint has changed!".to_string()
            }
            FingerprintWarning::InviteMismatch {
                contact_name,
                expected,
                ..
            } => {
                tracing::warn!(
                    %chat_id,
                    expected = %expected,
                    new = %prompt.fingerprint,
                    "INVITE FINGERPRINT MISMATCH: the dialled contact's invite named another key"
                );
                format!(
                    "SECURITY WARNING: {} answered with a key that is not the one in their invite",
                    contact_name
                )
            }
            FingerprintWarning::ContactAddressMismatch {
                contact_name,
                expected,
                ..
            } => {
                tracing::warn!(
                    %chat_id,
                    expected = %expected,
                    new = %prompt.fingerprint,
                    "CONTACT KEY MISMATCH: a connection from a saved contact's address presented another key"
                );
                format!(
                    "SECURITY WARNING: a connection from {}'s address presented a key that is not theirs",
                    contact_name
                )
            }
        };
        // The warning is about *this conversation's* person: name it by
        // the conversation, never by whoever the presented key belongs to
        // ("Bob's safety code changed" on Alice's conversation misframes
        // the one decision the warning exists for).
        let peer_name = match &warning {
            FingerprintWarning::KeyChanged { .. } | FingerprintWarning::InviteMismatch { .. } => {
                self.chats
                    .get(&chat_id)
                    .map(|c| c.title.clone())
                    .unwrap_or_else(|| prompt.peer_name.clone())
            }
            FingerprintWarning::ContactAddressMismatch { .. } => prompt.peer_name.clone(),
        };
        self.queue_fingerprint_request(PendingFingerprint {
            warning: Some(warning),
            peer_name,
            ..prompt
        });
        self.add_toast(ToastLevel::Warning, toast);
    }

    /// Title a conversation after the saved contact holding `fingerprint`,
    /// unless the user named it. Only for a key that has been *accepted* —
    /// with no warning standing against it — so a rejected key, or one the
    /// user was warned about, never renames the conversation it reached.
    pub(super) fn title_conversation_by_contact(&mut self, chat_id: Uuid, fingerprint: &str) {
        let Some(name) = self.contact_name_for_fingerprint(fingerprint) else {
            return;
        };
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            if !chat.title_is_custom {
                chat.title = name;
            }
        }
    }

    /// The saved contact an incoming connection's source address belongs to,
    /// when the key it presents is not that contact's — as a warning.
    ///
    /// Deliberately narrow, because an address is a hint, not an identity:
    /// only a direct or hole-punched connection names a source (a relayed one
    /// comes from the relay); addresses are compared as IP literals (no DNS);
    /// exactly one contact may hold the address (several people behind one
    /// NAT, or test peers on loopback, prove nothing); and a key this app
    /// already trusts — in a conversation or on a contact — is never flagged,
    /// so the warning fires once per new key, not on every reconnect.
    fn contact_address_mismatch(
        &self,
        peer_addr: &str,
        fingerprint: &str,
        chat_id: Uuid,
    ) -> Option<FingerprintWarning> {
        let source = source_ip(peer_addr)?;
        // Trusted anywhere — this conversation included, which is where a
        // returning peer is routed — or held by any contact: not a stranger.
        let this_chat_trusts_it = self
            .chats
            .get(&chat_id)
            .is_some_and(|c| c.peer_fingerprint.as_deref() == Some(fingerprint));
        if this_chat_trusts_it
            || self.fingerprint_known_trusted(fingerprint, chat_id)
            || self
                .contacts
                .values()
                .any(|c| c.fingerprint.as_deref() == Some(fingerprint))
        {
            return None;
        }
        let mut at_address = self.contacts.values().filter(|c| {
            c.trust_state != TrustState::Blocked
                && c.candidate_addresses()
                    .iter()
                    .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
                    .any(|a| canonical_ip(a.ip()) == source)
        });
        let contact = at_address.next()?;
        if at_address.next().is_some() {
            return None;
        }
        let expected = contact.fingerprint.clone()?;
        Some(FingerprintWarning::ContactAddressMismatch {
            contact_id: contact.id,
            contact_name: contact.name.clone(),
            expected,
        })
    }

    /// Has this fingerprint been *confirmed* outside `chat_id` — in another
    /// conversation, or on a `Verified`/`Trusted` contact? An imported invite
    /// alone (`Unverified`) must not pre-trust it.
    fn fingerprint_known_trusted(&self, fingerprint: &str, chat_id: Uuid) -> bool {
        self.chats
            .iter()
            // A key pinned by the auto-trust setting was never compared, so
            // it vouches for nothing.
            .any(|(id, c)| {
                *id != chat_id
                    && !c.key_unconfirmed
                    && c.peer_fingerprint.as_deref() == Some(fingerprint)
            })
            || self.contacts.values().any(|c| {
                c.fingerprint.as_deref() == Some(fingerprint)
                    && matches!(c.trust_state, TrustState::Verified | TrustState::Trusted)
            })
    }

    /// Tell a session task the outcome of its fingerprint check.
    pub(super) fn answer_fingerprint_check(&self, session_id: Uuid, accept: bool) {
        if let Some(tx) = self.fingerprint_confirm_senders.get(&session_id) {
            if let Err(e) = tx.send(accept) {
                tracing::error!(%session_id, "Failed to answer the fingerprint check: {}", e);
            }
        }
    }

    /// Handle a single session event
    pub(super) fn handle_session_event(&mut self, chat_id: Uuid, event: SessionEvent) {
        tracing::debug!("Handling session event for {}: {:?}", chat_id, event);

        match event {
            SessionEvent::Listening { port } => {
                tracing::info!("Session {} listening on port {}", chat_id, port);
                self.add_toast(ToastLevel::Info, format!("Listening on port {}", port));
            }

            SessionEvent::Connected { peer } => {
                self.on_connected(chat_id, peer);
            }

            SessionEvent::NewConnection {
                peer_addr,
                fingerprint,
                sas,
                chat_id: incoming_chat_id,
            } => {
                tracing::info!(
                    "New incoming connection from {} with chat_id {}, session_chat_id={}",
                    peer_addr,
                    incoming_chat_id,
                    chat_id,
                );
                if self.is_uninvited(chat_id, &fingerprint) {
                    tracing::warn!("Refused a stranger at a rendezvous kept for a lost peer");
                    self.quiet_sessions.insert(chat_id);
                    self.answer_fingerprint_check(chat_id, false);
                    return;
                }
                if !self.accept_incoming_connection(
                    chat_id,
                    incoming_chat_id,
                    &fingerprint,
                    &peer_addr,
                ) {
                    return;
                }
                self.handle_tofu_verification_from(
                    chat_id,
                    &fingerprint,
                    &peer_addr,
                    &sas,
                    Some(&peer_addr),
                );
            }

            SessionEvent::ShowFingerprintVerification {
                fingerprint,
                peer_name,
                sas,
                chat_id,
            } => {
                if !self.rejoin_existing_conversation(chat_id, &fingerprint) {
                    return;
                }
                self.handle_tofu_verification(chat_id, &fingerprint, &peer_name, &sas);
            }

            SessionEvent::Ready => {
                self.on_ready(chat_id);
            }

            SessionEvent::MessageReceived(ProtocolMessage::Bye { .. }) => {
                // Their session ends next (`Disconnected`), as their choice.
                self.said_goodbye.insert(chat_id);
                self.note_receipts_supported(chat_id);
            }
            SessionEvent::MessageReceived(frame) => {
                self.heard_from.insert(chat_id);
                let offer = matches!(frame, ProtocolMessage::FileMeta { .. });
                self.handle_peer_frame(chat_id, frame);
                if offer {
                    self.answer_spool(chat_id);
                }
            }
            SessionEvent::FileChunk { chunk, seq, .. } => {
                self.handle_peer_frame(chat_id, ProtocolMessage::FileChunk { chunk, seq });
            }

            SessionEvent::FileSendComplete { seq } => {
                self.on_file_sent(chat_id, seq);
            }

            SessionEvent::TextSendComplete { seq } => {
                self.on_text_sent(chat_id, seq);
            }

            SessionEvent::Disconnected => {
                self.on_disconnected(chat_id);
            }

            SessionEvent::Error(err) => {
                tracing::error!("Session {} error: {}", chat_id, err);
                if !self.quiet_sessions.contains(&chat_id)
                    && !self.is_quiet_attempt(chat_id)
                    && !self.reached_otherwise(chat_id)
                {
                    self.add_toast(ToastLevel::Error, format!("Connection error: {}", err));
                }
                self.fail_pending_file_sends(chat_id, "connection error");
            }

            SessionEvent::Warning(msg) => {
                tracing::warn!("Session {} warning: {}", chat_id, msg);
                if !self.is_quiet_attempt(chat_id) {
                    self.add_toast(ToastLevel::Warning, msg);
                }
            }
        }
    }

    /// The connection is up; the peer's key is not checked yet.
    fn on_connected(&mut self, chat_id: Uuid, peer: String) {
        tracing::info!("Session {} connected to {}", chat_id, peer);
        self.meta_mut(chat_id).connected = true;
        let hole_punched = is_hole_punched(&peer);
        let relayed = peer.starts_with("relay:");
        if hole_punched {
            self.add_toast(
                ToastLevel::Success,
                format!("Direct connection established (hole punched): {}", peer),
            );
        } else {
            self.add_toast(ToastLevel::Success, format!("Connected to {}", peer));
        }

        if let Some(chat) = self.chats.get_mut(&chat_id) {
            // Keep a title the user chose, and the name the peer
            // gave last time: a reconnect must not turn "Alice" back
            // into an address until her name arrives again.
            if !chat.title_is_custom {
                chat.title = chat.peer_name.clone().unwrap_or(peer);
            }
            chat.is_host_placeholder = false;
            // The label says which route won; a dial that fell back
            // from a dead direct address to the relay must not still
            // read as Direct.
            if hole_punched {
                chat.transport = Transport::Direct;
            } else if relayed {
                chat.transport = Transport::Relay;
            }
            // A new session restarts the wire seq; `recv_seq` must too.
            chat.reset_sequences();
        }
    }

    /// Both sides accepted the key: messages may flow.
    fn on_ready(&mut self, chat_id: Uuid) {
        tracing::info!("Session {} is ready", chat_id);
        self.add_toast(ToastLevel::Success, "Connection established!".to_string());
        self.ready_sessions.insert(chat_id);
        let conversation = self.chat_for_session(chat_id);
        self.forget_lost_link(conversation);
        // Our name, so the peer sees who this is rather than an
        // address or a key prefix.
        self.announce_profile(chat_id);
        // Only now: the peer's key has been accepted, so what was
        // written offline goes to the person it was written to.
        self.flush_queued_messages(chat_id);
    }

    /// The last frame of an outgoing file is on the wire.
    fn on_file_sent(&mut self, chat_id: Uuid, seq: u64) {
        let Some(PendingFileSend {
            filename,
            transfer_id,
            chat_id: target_chat,
            message_id,
        }) = self
            .pending_file_sends
            .get_mut(&chat_id)
            .and_then(|q| q.pop_front())
        else {
            tracing::warn!(seq = %seq, "FileSendComplete with no pending file send");
            return;
        };
        tracing::info!(file = %filename, seq = %seq, "File send complete (final frame on the wire)");
        self.outgoing_transfers.remove(&transfer_id);
        if let Some(state) = self.active_transfers.get_mut(&transfer_id) {
            state.received = state.size;
            state.status = TransferStatus::Completed;
        }
        // Wait for the peer's receipt to mark it delivered.
        self.register_awaiting_ack(chat_id, seq, target_chat, message_id);
        self.add_toast(ToastLevel::Success, format!("File sent: {}", filename));
    }

    /// An outgoing text is on the wire.
    fn on_text_sent(&mut self, chat_id: Uuid, seq: u64) {
        // The oldest queued text hit the wire with this seq (FIFO).
        match self
            .pending_text_sends
            .get_mut(&chat_id)
            .and_then(|q| q.pop_front())
        {
            Some((target_chat, message_id)) => {
                self.register_awaiting_ack(chat_id, seq, target_chat, message_id);
            }
            None => {
                tracing::warn!(seq = %seq, "TextSendComplete with no pending text send");
            }
        }
    }

    /// The session is over, whatever ended it: say so if it is news, settle what
    /// was in flight, and drop what the session leaves behind.
    fn on_disconnected(&mut self, chat_id: Uuid) {
        tracing::warn!("Session {} disconnected", chat_id);
        let failed_dial = self.is_failed_dial(chat_id);
        let is_listener = self
            .chats
            .get(&chat_id)
            .is_some_and(|c| c.is_host_placeholder);
        let quiet = self.quiet_sessions.remove(&chat_id);
        // A verified session that ended without the peer's `Bye`: a
        // dropped network, a reset, a truncated frame, or a peer
        // older than `Bye`. Not "they left" — that, only the peer
        // can say, inside the encrypted session.
        let said_goodbye = self.said_goodbye.remove(&chat_id);
        let lost = self.ready_sessions.contains(&chat_id) && !said_goodbye;
        // What left this device without a receipt may never have
        // arrived — a peer that was still deciding whether to trust
        // us drops it, and so does a dying socket. Put those texts back
        // in the queue so they go again with the next session instead
        // of reading "sent" forever.
        let never_answered = never_confirmed(&self.accepted_at_prompt, &self.heard_from, chat_id);
        let was_ready = self.ready_sessions.contains(&chat_id);
        let (requeued, unconfirmed) = self.requeue_unacknowledged(chat_id);
        for filename in &unconfirmed {
            self.add_toast(
                ToastLevel::Warning,
                format!("No confirmation that this file arrived: {}", filename),
            );
        }
        // The peer is still reached: this was the older of two sessions.
        let replaced = self.reached_otherwise(chat_id);
        // A peer that blocked or refused us lets our side get as far as
        // ready, then hangs up without a word. Dialling that again
        // would only ring at their door for an hour.
        let heard = self.heard_from.contains(&chat_id);
        let retrying = self.is_quiet_attempt(chat_id) || (self.is_automatic(chat_id) && !heard);
        if lost && !quiet && !replaced && heard {
            self.remember_lost_link(chat_id);
        }
        self.automatic_attempt_failed(chat_id);
        if !failed_dial && !is_listener && !quiet && !replaced && !retrying {
            let unanswered = was_ready && never_answered;
            self.announce_disconnection(chat_id, requeued, lost, unanswered);
        }
        self.fail_pending_file_sends(chat_id, "connection lost");
        // Fail receives before dropping `chat_id_mapping`, which is how a
        // host-side session id resolves to the transfer's conversation.
        self.fail_incoming_transfers(chat_id, "connection lost");

        // Resolved before the mapping goes: it is how they are found.
        let abandoned = self.abandoned_incoming(chat_id);
        let conversation = self.chat_for_session(chat_id);
        self.teardown_session(chat_id);
        self.chat_id_mapping.retain(|_, v| *v != chat_id);
        // Another session already carries the conversation: what this
        // one had not delivered goes out there, now.
        if self.is_ready(&conversation) {
            self.flush_queued_messages(self.session_for_chat(conversation));
        }
        for incoming in abandoned {
            tracing::info!(%incoming, "Dropped an incoming conversation that was never verified");
            self.chats.remove(&incoming);
        }

        if failed_dial {
            tracing::info!(%chat_id, "Dropped a dial that never connected");
            self.chats.remove(&chat_id);
        }

        // A dead listener's placeholder would make `check_rehost_needed`
        // think it is still hosting; drop it so auto-rehost rebinds.
        if self
            .chats
            .get(&chat_id)
            .is_some_and(|c| c.is_host_placeholder)
        {
            tracing::info!(%chat_id, "Host placeholder removed: its listener is gone");
            self.chats.remove(&chat_id);
        }
    }

    /// A dial that never reached anyone: no key, nothing written,
    /// no name, no contact. It is a failed attempt, not a
    /// conversation — kept, every typo'd address stayed in the
    /// list (above the real conversations) as an empty "127.0.0.1:…".
    fn is_failed_dial(&self, chat_id: Uuid) -> bool {
        let dialled = self.session_meta.get(&chat_id).is_some_and(|m| m.outgoing);
        self.chats.get(&chat_id).is_some_and(|c| {
            // Started by this app: at an address, or with a relay code.
            (dialled || c.dial_address.is_some())
                && !c.is_host_placeholder
                && c.peer_fingerprint.is_none()
                && c.messages.is_empty()
                && !c.title_is_custom
        }) && !self.contact_to_chat.values().any(|v| *v == chat_id)
    }

    /// Tell the user a session ended. `requeued` texts will go again with the
    /// next one; `unanswered` means the peer never confirmed the safety code.
    fn announce_disconnection(
        &mut self,
        chat_id: Uuid,
        requeued: usize,
        lost: bool,
        unanswered: bool,
    ) {
        let display = self.chat_for_session(chat_id);
        let name = self
            .chats
            .get(&display)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        // Messages that did not get through are the news: say
        // that, rather than a bare "X disconnected" next to a
        // message that still read "sent".
        let toast = match (requeued, name.is_empty()) {
            (0, true) => "Connection lost".to_string(),
            (0, false) if unanswered => {
                format!("The connection to {} ended before they confirmed your safety code", name)
            }
            (0, false) if lost => format!("Connection to {} lost", name),
            (0, false) => format!("{} disconnected", name),
            (1, _) => format!(
                "{} disconnected — 1 message did not get through and will be sent again when you reconnect",
                name
            ),
            (n, _) => format!(
                "{} disconnected — {} messages did not get through and will be sent again when you reconnect",
                name, n
            ),
        };
        self.add_toast(ToastLevel::Warning, toast);
    }

    /// Incoming conversations this session opened that were never verified and
    /// hold nothing: a caller that hung up before the user accepted it. Kept,
    /// each throwaway key left a persisted "Peer ab12…" behind forever (audit
    /// NET-05).
    fn abandoned_incoming(&self, chat_id: Uuid) -> Vec<Uuid> {
        self.chat_id_mapping
            .iter()
            .filter(|(incoming, session)| **session == chat_id && **incoming != chat_id)
            .map(|(incoming, _)| *incoming)
            .filter(|incoming| {
                self.chats.get(incoming).is_some_and(|c| {
                    c.peer_fingerprint.is_none()
                        && c.messages.is_empty()
                        && !c.title_is_custom
                        && !c.is_host_placeholder
                }) && !self.contact_to_chat.values().any(|v| v == incoming)
            })
            .collect()
    }

    /// Whether a caller's offered conversation id may be used as is. The id is the
    /// caller's to choose and nothing is verified yet, so it must not name this
    /// session itself (which the host's own proof just told them: the placeholder
    /// was then deleted under the prompt, leaving a session nobody could see) nor
    /// a conversation with a live session, except its own verified peer returning.
    fn may_use_offered_id(&self, offered: Uuid, session_id: Uuid, fingerprint: &str) -> bool {
        offered != session_id
            && (!self.sessions.contains_key(&self.session_for_chat(offered))
                || self
                    .chats
                    .get(&offered)
                    .is_some_and(|c| c.peer_fingerprint.as_deref() == Some(fingerprint)))
    }

    /// A host listener accepted a peer: route the session into a conversation —
    /// an idle existing one with the same (verified) fingerprint, so reconnects
    /// do not fragment history, else the client's offered chat id. `false` when
    /// the session was dropped because the peer is already reached by a better
    /// one (see `keep_one_session`).
    fn accept_incoming_connection(
        &mut self,
        session_id: Uuid,
        offered_chat_id: Uuid,
        fingerprint: &str,
        peer_addr: &str,
    ) -> bool {
        let Some(freed) = self.keep_one_session(session_id, fingerprint) else {
            self.remove_host_placeholder(session_id);
            return false;
        };
        let chat_id = self
            .idle_conversation_with(fingerprint, session_id)
            // The peer's previous session may have been waiting on its first
            // safety-code prompt, in a conversation that holds no key yet.
            .or_else(|| freed.into_iter().find(|c| self.chats.contains_key(c)))
            .unwrap_or_else(|| {
                if self.may_use_offered_id(offered_chat_id, session_id, fingerprint) {
                    offered_chat_id
                } else {
                    tracing::warn!(%offered_chat_id, "Offered conversation id is in use; opening a new one");
                    Uuid::new_v4()
                }
            });
        self.chat_id_mapping.insert(chat_id, session_id);
        tracing::debug!(
            "Mapped incoming chat {} to session chat {}",
            chat_id,
            session_id
        );

        // Inherit the accepting listener's transport (a relay listener makes a
        // Relay chat) unless the rendezvous hole punched a direct socket.
        let transport = if is_hole_punched(peer_addr) {
            Transport::Direct
        } else {
            self.chats
                .get(&session_id)
                .map(|c| c.transport)
                .unwrap_or(Transport::Direct)
        };

        // Create the conversation, or reset an existing one for its new session.
        // A new chat starts with no `peer_fingerprint`, so TOFU actually runs:
        // pre-filling the peer's own made the check trivially "match" and
        // auto-trusted every caller.
        let title = format!(
            "Peer {}",
            crate::util::format_fingerprint_short(fingerprint)
        );
        self.chats
            .entry(chat_id)
            .and_modify(|c| {
                c.transport = transport;
                c.reset_sequences();
            })
            .or_insert_with(|| Chat::new(chat_id, title, ChatKind::Dm, transport));

        // The listener's placeholder is consumed; auto-rehost spawns a new one.
        if self
            .chats
            .get(&session_id)
            .is_some_and(|c| c.is_host_placeholder)
        {
            tracing::debug!("Removing consumed host placeholder chat {}", session_id);
            self.chats.remove(&session_id);
        }
        true
    }

    /// The dialing side of "a returning peer belongs in ONE conversation": once
    /// the peer is verified, a fresh empty chat whose peer already has an idle
    /// conversation is folded into it via `chat_id_mapping`, like a host-side
    /// session. TOFU then runs against that conversation's stored fingerprint.
    /// `false` when the session was dropped because the peer is already reached
    /// by a better one (see `keep_one_session`).
    fn rejoin_existing_conversation(&mut self, session_id: Uuid, fingerprint: &str) -> bool {
        let kept = self.keep_one_session(session_id, fingerprint);
        let is_fresh = self
            .chats
            .get(&session_id)
            .is_some_and(|c| c.peer_fingerprint.is_none() && c.messages.is_empty());
        let Some(freed) = kept else {
            self.teardown_session(session_id);
            if is_fresh {
                self.chats.remove(&session_id);
                self.contact_to_chat.retain(|_, chat| *chat != session_id);
            }
            return false;
        };
        // An unverified conversation the replaced session had opened for the
        // same person holds nothing: this one takes its place.
        for id in freed {
            let empty = self
                .chats
                .get(&id)
                .is_some_and(|c| c.peer_fingerprint.is_none() && c.messages.is_empty());
            if id != session_id && empty {
                self.chats.remove(&id);
            }
        }
        let Some(fresh) = self.chats.get(&session_id) else {
            return true;
        };
        // A chat that already has a peer or history is not a fresh dial.
        if !is_fresh {
            return true;
        }
        let transport = fresh.transport;
        let dialled = fresh.dial_address.clone();
        let Some(existing) = self.idle_conversation_with(fingerprint, session_id) else {
            return true;
        };
        tracing::info!(%session_id, conversation = %existing, "Reconnected peer routed into its existing conversation");
        self.chats.remove(&session_id);
        self.chat_id_mapping.insert(existing, session_id);
        if let Some(chat) = self.chats.get_mut(&existing) {
            chat.transport = transport;
            chat.reset_sequences();
            // The address that just reached them is the one to redial.
            if dialled.is_some() {
                chat.dial_address = dialled;
            }
        }
        for chat in self.contact_to_chat.values_mut() {
            if *chat == session_id {
                *chat = existing;
            }
        }
        true
    }

    /// One application frame from the peer. The app-layer replay check runs
    /// first: every sequenced frame must climb above the last one accepted.
    fn handle_peer_frame(&mut self, session_id: Uuid, frame: ProtocolMessage) {
        tracing::debug!("Session {} received message: {:?}", session_id, frame);
        let chat_id = self.chat_for_session(session_id);
        let Some(chat) = self.chats.get_mut(&chat_id) else {
            tracing::error!("Chat {} not found for received message", chat_id);
            return;
        };
        if let Some(seq) = frame.seq() {
            let last = chat.recv_seq;
            if !chat.accept_seq(seq) {
                tracing::warn!(
                    "Received {:?} with invalid sequence number for chat {}. Expected > {}, got {}. Discarding.",
                    frame, chat_id, last, seq
                );
                return;
            }
        }

        match frame {
            ProtocolMessage::Text {
                text,
                seq,
                timestamp,
            } => {
                self.receive_text(chat_id, text, chrono::Utc::now(), timestamp, seq);
            }
            ProtocolMessage::TextChunk {
                message_id,
                chunk_index,
                total_chunks,
                text_part,
                timestamp,
                seq,
            } => match self.register_incoming_text_chunk(
                chat_id,
                message_id,
                chunk_index,
                total_chunks,
                text_part,
                timestamp,
            ) {
                // Chunks arrive in order, so the last one's seq gets the receipt.
                Ok(Some((text, assembled_at))) => {
                    tracing::info!(
                        "Reassembled large text message {} for chat {}",
                        message_id,
                        chat_id
                    );
                    self.receive_text(chat_id, text, assembled_at, timestamp, seq);
                }
                Ok(None) => tracing::trace!(
                    "Buffered text chunk {}/{} for chat {}",
                    chunk_index + 1,
                    total_chunks,
                    chat_id
                ),
                Err(e) => {
                    tracing::warn!(
                        "Discarding large text message {} for chat {}: {}",
                        message_id,
                        chat_id,
                        e
                    );
                    self.incoming_text_messages.remove(&(chat_id, message_id));
                    self.add_toast(
                        ToastLevel::Warning,
                        "A large incoming message could not be reconstructed.".to_string(),
                    );
                }
            },
            ProtocolMessage::FileMeta { filename, size, .. } => {
                self.receive_file_offer(chat_id, &filename, size);
            }
            ProtocolMessage::FileChunk { chunk, .. } => self.receive_file_chunk(chat_id, &chunk),
            ProtocolMessage::FileEnd { seq } => self.receive_file_end(chat_id, seq),
            ProtocolMessage::FileCancel { .. } => {
                tracing::info!("Peer cancelled the file transfer for chat {}", chat_id);
                self.handle_peer_file_cancel(chat_id);
            }
            ProtocolMessage::Ping { seq } => tracing::trace!("Received ping with seq {}", seq),
            ProtocolMessage::TypingStart { .. } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.peer_typing = true;
                    chat.typing_since = Some(std::time::Instant::now());
                }
            }
            ProtocolMessage::TypingStop { .. } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.clear_typing();
                }
            }
            // Keyed by session id: that is where the wire seq was stamped.
            ProtocolMessage::Ack { acked_seq, .. } => {
                self.note_receipts_supported(session_id);
                self.mark_delivered(session_id, acked_seq)
            }
            ProtocolMessage::Profile { name, .. } => {
                self.note_receipts_supported(session_id);
                self.apply_peer_profile(chat_id, &name)
            }
            // The session layer keeps the clock; here it only shows what the
            // peer's app is capable of.
            ProtocolMessage::Presence { .. } => self.note_receipts_supported(session_id),
            other => {
                tracing::warn!(
                    "Received unhandled protocol message in message loop: {:?}",
                    other
                );
            }
        }
    }

    /// The peer announced its display name. It names the conversation unless
    /// the user named it, or a saved contact holding this key does (a name the
    /// user chose or accepted beats one the peer chose for itself). Display
    /// only: the name is self-asserted and never touches trust.
    fn apply_peer_profile(&mut self, chat_id: Uuid, raw: &str) {
        let Some(name) = messenger_core::util::clean_display_name(raw) else {
            return;
        };
        let contact_named = self
            .chats
            .get(&chat_id)
            .and_then(|c| c.peer_fingerprint.clone())
            .and_then(|fp| self.contact_name_for_fingerprint(&fp))
            .is_some_and(|n| !n.trim().is_empty());
        let Some(chat) = self.chats.get_mut(&chat_id) else {
            return;
        };
        if !chat.title_is_custom && !contact_named {
            chat.title = name.clone();
        }
        chat.peer_name = Some(name);
    }

    /// The peer sent a frame that only apps which acknowledge messages send.
    fn note_receipts_supported(&mut self, session_id: Uuid) {
        let chat_id = self.chat_for_session(session_id);
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            chat.peer_sends_receipts = true;
        }
    }

    /// Record a peer's text, notify, and acknowledge `ack_seq` once it is
    /// saved. `sent_at` is the sender's timestamp, the same on a resend.
    fn receive_text(
        &mut self,
        chat_id: Uuid,
        text: String,
        timestamp: chrono::DateTime<chrono::Utc>,
        sent_at: u64,
        ack_seq: u64,
    ) {
        let preview = Self::preview_text_for_notification(&text);
        let Some(chat) = self.chats.get_mut(&chat_id) else {
            return;
        };
        if Self::already_received(chat, &text, sent_at) {
            tracing::info!(%chat_id, "a message received earlier was sent again; acknowledging it");
            self.acknowledge_when_saved(chat_id, ack_seq);
            return;
        }
        chat.messages.push(Message {
            sent_at: (sent_at != 0).then_some(sent_at),
            ..Message::received(MessageContent::Text { text }, timestamp)
        });
        chat.clear_typing();
        self.acknowledge_when_saved(chat_id, ack_seq);
        self.notify_incoming_message(chat_id, &preview);
        tracing::info!("Added received message to chat {}", chat_id);
    }

    /// The peer offered a file: register the transfer and open its spool.
    fn receive_file_offer(&mut self, chat_id: Uuid, filename: &str, size: u64) {
        tracing::info!("Received file metadata: {} ({} bytes)", filename, size);
        // One file at a time per sender: a new offer abandons the previous one.
        if let Some(abandoned) = self.streaming_transfer(chat_id) {
            tracing::warn!(%abandoned, "a new file offer arrived before the previous one finished");
            self.pending_file_end.remove(&abandoned);
            self.discard_spool(abandoned, "superseded");
            let filename = self.set_transfer_status(
                abandoned,
                TransferStatus::Failed("the sender started another file".to_string()),
            );
            // The new offer purges finished transfers from the list at once,
            // so the failed row is never seen: without this the half-received
            // file just vanished from the screen.
            self.add_toast(
                ToastLevel::Warning,
                format!("File transfer interrupted (the sender started another file): {filename}"),
            );
        }
        let transfer_id = match self.start_receiving_file(chat_id, filename, size) {
            Ok(id) => id,
            Err(e) => {
                tracing::error!("Failed to start receiving file: {}", e);
                self.refuse_file_offer(chat_id, &e.to_string());
                return;
            }
        };
        if let Err(e) = self.open_spool(transfer_id, filename, size) {
            tracing::error!("Failed to create incoming file: {}", e);
            // Fail it, or it blocks the conversation's next offer forever.
            self.set_transfer_status(transfer_id, TransferStatus::Failed(e.to_string()));
            self.refuse_file_offer(chat_id, &e.to_string());
        }
    }

    /// Refuse the file the peer just offered and tell the sender to stop.
    fn refuse_file_offer(&mut self, chat_id: Uuid, reason: &str) {
        self.incoming_streams.remove(&chat_id);
        self.send_control(chat_id, ProtocolMessage::FileCancel { seq: 0 });
        self.add_toast(
            ToastLevel::Error,
            format!("Failed to receive file: {}", reason),
        );
    }

    /// Spool one chunk of the active incoming transfer. A live session's
    /// chunks never get here, they are written by its own task (see
    /// [`spool::forward_session_events`]); this serves events fed in directly.
    fn receive_file_chunk(&mut self, chat_id: Uuid, chunk: &[u8]) {
        // Chunks of a refused, declined or failed offer have nowhere to go.
        let Some(transfer_id) = self.streaming_transfer(chat_id) else {
            return;
        };
        if let Some(spool) = self.incoming_files.get(&transfer_id) {
            spool.write(chunk);
        }
        self.sync_incoming_spool(transfer_id);
    }

    /// Tell the session's writer where the chunks of the file just offered go:
    /// exactly one answer per offer, because it waits for one.
    fn answer_spool(&self, session_id: Uuid) {
        let Some(answers) = self.spool_answers.get(&session_id) else {
            return;
        };
        let spool = self
            .streaming_transfer(self.chat_for_session(session_id))
            .and_then(|id| self.incoming_files.get(&id).cloned());
        let _ = answers.send(spool);
    }

    /// The peer finished sending: finalize, or hold until the user decides.
    fn receive_file_end(&mut self, chat_id: Uuid, seq: u64) {
        let Some(transfer_id) = self.incoming_streams.remove(&chat_id) else {
            return;
        };
        self.sync_incoming_spool(transfer_id);
        let Some(status) = self
            .active_transfers
            .get(&transfer_id)
            .map(|t| t.status.clone())
        else {
            return;
        };
        if !status.is_active() {
            return; // declined or failed while it was still streaming
        }
        if status == TransferStatus::AwaitingAcceptance {
            // Hold the spool and the FileEnd seq (for the receipt) until the
            // user decides.
            tracing::info!("File fully received; holding until the user accepts");
            self.pending_file_end.insert(transfer_id, Some(seq));
        } else {
            tracing::info!("File transfer completed");
            self.finalize_incoming_file(transfer_id, Some(seq));
        }
    }

    /// The peer's delivery receipt for the frame we sent as `acked_seq`.
    fn mark_delivered(&mut self, session_id: Uuid, acked_seq: u64) {
        let Some((chat_id, message_id)) = self.awaiting_ack.remove(&(session_id, acked_seq)) else {
            tracing::debug!(
                "Ack for unknown seq {} on session {} (already acked, or sent before restart)",
                acked_seq,
                session_id
            );
            return;
        };
        if let Some(message) = self
            .chats
            .get_mut(&chat_id)
            .and_then(|c| c.messages.iter_mut().find(|m| m.id == message_id))
        {
            message.delivered = true;
            message.awaiting_receipt = false;
            message.failed = false;
            tracing::debug!(
                "Message {} in chat {} marked delivered",
                message_id,
                chat_id
            );
        }
    }

    /// Resolve a background UPnP mapping attempt (on failure, hosting stays
    /// LAN/relay-only).
    fn poll_upnp_result(&mut self) {
        let Some(rx) = self.pending_upnp.as_mut() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(mapping)) => {
                let addr = mapping.to_host_port();
                let proto = match mapping.protocol {
                    crate::network::nat::Protocol::Upnp => "UPnP",
                    crate::network::nat::Protocol::NatPmp => "NAT-PMP",
                };
                tracing::info!(%addr, protocol = proto, "port mapping active");
                self.add_toast(
                    ToastLevel::Success,
                    format!("{}: reachable from the internet at {}", proto, addr),
                );
                self.external_address = Some(addr);
                self.pending_upnp = None;
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "UPnP mapping failed");
                self.add_toast(
                    ToastLevel::Warning,
                    format!("UPnP port mapping failed: {} (LAN/relay still work)", e),
                );
                self.pending_upnp = None;
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                self.pending_upnp = None;
            }
        }
    }

    /// An idle (no live session), non-placeholder conversation other than
    /// `exclude` that already holds `fingerprint`.
    fn idle_conversation_with(&self, fingerprint: &str, exclude: Uuid) -> Option<Uuid> {
        self.chats
            .iter()
            .filter(|(id, c)| {
                **id != exclude
                    && c.peer_fingerprint.as_deref() == Some(fingerprint)
                    && !c.is_host_placeholder
                    && !self.is_connected(id)
            })
            // Always the same one, should there be several: map order changes
            // from one run to the next.
            .max_by_key(|(id, c)| (c.messages.len(), std::cmp::Reverse(c.created_at), **id))
            .map(|(id, _)| *id)
    }
}

/// The user accepted this peer's code and never heard from them: it ended while
/// they were still at their own prompt. (Without the prompt here the key was already known on both
/// sides, and silence means nothing.)
fn never_confirmed(
    accepted: &std::collections::HashSet<Uuid>,
    heard: &std::collections::HashSet<Uuid>,
    session_id: Uuid,
) -> bool {
    accepted.contains(&session_id) && !heard.contains(&session_id)
}

/// A `p2p:` peer label means the relay rendezvous hole punched a direct socket.
fn is_hole_punched(peer: &str) -> bool {
    peer.starts_with("p2p:")
}

/// The source IP a listener's peer label names: `a.b.c.d:port` for a direct
/// connection, `p2p:a.b.c.d:port` for a hole-punched one. A relayed
/// connection (`relay:<server>`) comes from the relay, so it names nobody.
fn source_ip(peer_label: &str) -> Option<std::net::IpAddr> {
    let addr = peer_label.strip_prefix("p2p:").unwrap_or(peer_label);
    let addr: std::net::SocketAddr = addr.parse().ok()?;
    Some(canonical_ip(addr.ip()))
}

/// An IPv4-mapped IPv6 address is the IPv4 address it names (a dual-stack
/// listener reports `::ffff:a.b.c.d` for an IPv4 caller).
fn canonical_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4),
        v4 => v4,
    }
}
