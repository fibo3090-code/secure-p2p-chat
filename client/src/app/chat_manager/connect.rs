//! Establishing sessions: hosting (direct and via relay), connecting (by
//! address, relay code, or contact), and TOFU fingerprint confirmation.

use super::*;
use std::future::Future;

/// The session task's ends of the channels a session is driven through.
pub(super) struct SessionChannels {
    pub to_app_tx: mpsc::UnboundedSender<SessionEvent>,
    pub from_app_rx: mpsc::UnboundedReceiver<ProtocolMessage>,
    pub file_rx: mpsc::Receiver<ProtocolMessage>,
    pub confirm_rx: mpsc::UnboundedReceiver<bool>,
}

impl ChatManager {
    /// Send the user's accept/reject decision to the session task. `chat_id` is
    /// the SESSION id the prompt carried; accepting persists the fingerprint.
    pub fn confirm_fingerprint(&mut self, chat_id: Uuid, accept: bool) -> Result<()> {
        tracing::info!(chat_id = %chat_id, accept = %accept, "Confirming fingerprint");
        let Some(tx) = self.fingerprint_confirm_senders.get(&chat_id).cloned() else {
            tracing::error!("No confirmation channel for chat {}", chat_id);
            bail!("No confirmation channel for chat {}", chat_id);
        };

        // Remove *this session's* prompt (rejected ones too: that session dies).
        let pending = self.take_fingerprint_request(chat_id);

        // On accept, persist the fingerprint before confirming the session.
        if let Some(PendingFingerprint {
            fingerprint: fp,
            warning,
            ..
        }) = pending.filter(|_| accept)
        {
            // In host mode the session id is the placeholder's, while the
            // fingerprint belongs on the incoming chat the peer created.
            let target_chat_id = self.chat_for_session(chat_id);
            if let Some(chat) = self.chats.get_mut(&target_chat_id) {
                tracing::debug!("Storing verified fingerprint for chat {}", target_chat_id);
                chat.peer_fingerprint = Some(fp.clone());
                chat.key_unconfirmed = false;
            }
            // The user was told this is not the key in the contact's invite,
            // compared the safety code, and accepted it anyway. The contact
            // follows that decision: left on the invite's key, blocking it
            // later would block a key that never connects, and every
            // reconnect would warn about the key just accepted. Only ever on
            // an explicit accept *of a warning* — never silently.
            //
            // When the conversation's own key changed too, the prompt led with
            // `KeyChanged` (the stronger claim) and the invite mismatch was
            // not named in it — but the accepted key contradicts the invite
            // all the same, so the session's expected key decides here, not
            // just the warning that happened to be shown.
            let rebind = match &warning {
                Some(FingerprintWarning::InviteMismatch { contact_id, .. }) => Some(*contact_id),
                Some(FingerprintWarning::KeyChanged { .. }) => self
                    .expected_fingerprints
                    .get(&chat_id)
                    .filter(|e| !e.fingerprint.eq_ignore_ascii_case(&fp))
                    .map(|e| e.contact_id),
                // An address is a hint, not an identity claim: the contact
                // keeps its key, and this session keeps its own conversation.
                Some(FingerprintWarning::ContactAddressMismatch { .. }) | None => None,
            };
            if let Some(contact_id) = rebind {
                self.rebind_contact_fingerprint(contact_id, &fp);
            }
            // Accepted with nothing against it: now the conversation may take
            // the name of the contact holding this key. After a warning it
            // keeps the name it had — the user accepted a key, not a rename.
            if warning.is_none() {
                self.title_conversation_by_contact(target_chat_id, &fp);
            }
            // A user-confirmed fingerprint also verifies the matching contact.
            self.promote_contact_verified(target_chat_id, &fp);
            self.accepted_at_prompt.insert(chat_id);
        }

        if !accept {
            // The user just said no: "you refused their safety code" and
            // "X disconnected" after it only repeat that.
            self.quiet_sessions.insert(chat_id);
        }
        tx.send(accept)
            .map_err(|e| anyhow!("Failed to send confirmation: {}", e))
    }

    /// The user refused a peer's fingerprint: end the session, and delete the
    /// conversation only if this connection created it (empty, unverified). A
    /// known conversation whose key changed keeps its history.
    pub fn reject_fingerprint(&mut self, session_id: Uuid) -> Result<()> {
        let conversation = self.resolve_display_chat_id(session_id);
        let created_by_this_connection = self
            .chats
            .get(&conversation)
            .is_some_and(|c| c.peer_fingerprint.is_none() && c.messages.is_empty());
        let answered = self.confirm_fingerprint(session_id, false);
        if created_by_this_connection {
            self.delete_chat(session_id);
        }
        answered
    }

    /// Refuse a caller at the safety-code prompt *and* block their key, so the
    /// same person cannot ring again (each "Reconnect" on their side otherwise
    /// put a new prompt in front of the user, as often as they liked).
    pub fn reject_and_block_fingerprint(&mut self, session_id: Uuid) -> Result<()> {
        let prompt = self
            .fingerprint_verification_requests
            .iter()
            .find(|p| p.session_id == session_id)
            .map(|p| (p.fingerprint.clone(), p.peer_name.clone()))
            .ok_or_else(|| anyhow!("No connection is waiting for that answer"))?;
        // The block is what the user asked for, and it must not depend on the
        // session still being alive: one that already hung up has nothing to
        // refuse, so that "failure" is not reported as the command failing
        // (it left the prompt queued and the block unsaved until the next
        // poll).
        if let Err(e) = self.reject_fingerprint(session_id) {
            tracing::info!(%session_id, "Session already gone when refused: {e}");
            self.take_fingerprint_request(session_id);
        }
        self.block_fingerprint(&prompt.0, &prompt.1).map(|_| ())
    }

    /// Wire up a session and spawn the task that runs it (`run` gets the task's
    /// channel ends). State is registered before the session dials, so any
    /// failure is reported as `Error` (prefixed with `failure`) then
    /// `Disconnected`, which is what clears that state.
    pub(super) fn spawn_session<F, Fut>(&mut self, chat_id: Uuid, failure: &'static str, run: F)
    where
        F: FnOnce(SessionChannels) -> Fut,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let (to_app_tx, from_session) = mpsc::unbounded_channel();
        let (to_manager, to_app_rx) = mpsc::unbounded_channel();
        let (answer_tx, answers) = mpsc::unbounded_channel();
        // Ends by itself when the session's sender or the manager's receiver
        // goes away.
        tokio::spawn(spool::forward_session_events(
            from_session,
            to_manager,
            answers,
        ));
        self.spool_answers.insert(chat_id, answer_tx);
        let (from_app_tx, from_app_rx) = mpsc::unbounded_channel();
        let (file_tx, file_rx) = mpsc::channel(FILE_LANE_CAPACITY);
        let (confirm_tx, confirm_rx) = mpsc::unbounded_channel();

        let failure_tx = to_app_tx.clone();
        let session = run(SessionChannels {
            to_app_tx,
            from_app_rx,
            file_rx,
            confirm_rx,
        });
        let task = tokio::spawn(async move {
            if let Err(e) = session.await {
                tracing::error!("{}: {}", failure, e);
                let _ = failure_tx.send(SessionEvent::Error(format!("{}: {}", failure, e)));
                let _ = failure_tx.send(SessionEvent::Disconnected);
            }
        });

        self.session_epoch = self.session_epoch.wrapping_add(1);
        self.quiet_sessions.remove(&chat_id);
        self.session_meta.insert(chat_id, Default::default());
        self.sessions.insert(
            chat_id,
            SessionHandle {
                from_app_tx,
                file_tx,
            },
        );
        self.register_session_task(chat_id, task);
        self.session_events
            .insert(chat_id, Arc::new(Mutex::new(to_app_rx)));
        self.fingerprint_confirm_senders.insert(chat_id, confirm_tx);
    }

    /// Before starting a listener: drop a placeholder whose session is gone
    /// (with its task, or it keeps the port bound), and report a live one.
    fn live_host_placeholder(&mut self, relay: bool) -> Option<Uuid> {
        let id = self
            .chats
            .values()
            .find(|c| c.is_host_placeholder && (c.transport == Transport::Relay) == relay)
            .map(|c| c.id)?;
        if self.sessions.contains_key(&id) {
            return Some(id);
        }
        tracing::warn!(%id, "Removed stale placeholder host before restarting");
        self.remove_host_placeholder(id);
        None
    }

    /// Start hosting on specified port
    pub async fn start_host(&mut self, port: u16, privkey: RsaPrivateKey) -> Result<Uuid> {
        if self.live_host_placeholder(false).is_some() {
            self.add_toast(
                ToastLevel::Info,
                format!("Already listening on port {}", port),
            );
            tracing::info!(port = %port, "start_host skipped: active placeholder host exists");
            bail!("Already listening on port {}", port);
        }

        let chat_id = Uuid::new_v4();
        tracing::info!(chat_id = %chat_id, port = %port, "start_host called");

        // Bind BEFORE creating any state, so a failed bind cannot leave a
        // phantom "Host on :port" conversation that reports itself connected.
        let listener = match crate::network::bind_host_listener(port).await {
            Ok(listener) => listener,
            Err(e) => {
                tracing::error!(port = %port, error = %e, "Could not bind host listener");
                // Stop claiming to host after repeated failures (auto-rehost
                // is a timer).
                self.rehost_failures = self.rehost_failures.saturating_add(1);
                if self.rehost_failures >= MAX_CONSECUTIVE_REHOST_FAILURES {
                    self.stop_hosting();
                    self.add_toast(ToastLevel::Error, format!("Stopped hosting — {}", e));
                }
                return Err(e);
            }
        };
        self.rehost_failures = 0;
        // The port actually bound (the request may be 0), which everything
        // downstream must advertise and rebind.
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(port);

        let password = self.connection_password.clone();
        let limiter = self.host_limiter.clone();
        self.spawn_session(chat_id, "Hosting stopped", move |ch| {
            run_host_session(
                listener,
                privkey,
                ch.to_app_tx,
                ch.from_app_rx,
                ch.file_rx,
                ch.confirm_rx,
                chat_id,
                password,
                limiter,
            )
        });
        self.insert_host_placeholder(chat_id, format!("Host on :{}", port), Transport::Direct);

        self.is_hosting = true;
        self.hosting_port = Some(port);
        // No toast here: the session's `SessionEvent::Listening` announces the
        // listener once it is running, and saying it here as well stacked two
        // identical notices on every host start.
        tracing::debug!(chat_count = %self.chats.len(), session_count = %self.sessions.len(), "Host session initialized");

        if self.config.enable_upnp && self.upnp_cancel.is_none() {
            self.start_port_mapping(port);
        }
        Ok(chat_id)
    }

    /// Best-effort UPnP / NAT-PMP mapping in the background (the result lands
    /// via `poll_session_events`). Renews the lease until `upnp_cancel` is
    /// dropped, then unmaps.
    fn start_port_mapping(&mut self, port: u16) {
        use crate::network::nat;
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        self.pending_upnp = Some(result_rx);
        self.upnp_cancel = Some(cancel_tx);
        tokio::spawn(async move {
            // Cancellation-aware: no mapping is created after hosting stopped.
            let first = tokio::select! {
                m = nat::map_port(port) => m,
                _ = &mut cancel_rx => return,
            };
            let protocol = first.as_ref().ok().map(|m| m.protocol);
            let _ = result_tx.send(first);
            // `protocol` tracks the one in force, since a renewal may switch.
            let Some(mut protocol) = protocol else { return };
            loop {
                tokio::select! {
                    // One future, so a cancel aborts even a slow remap.
                    remapped = async {
                        tokio::time::sleep(nat::RENEW_AFTER).await;
                        // Transient errors are ignored: the lease is still valid.
                        nat::map_port(port).await
                    } => {
                        if let Ok(m) = remapped {
                            protocol = m.protocol;
                        }
                    }
                    _ = &mut cancel_rx => {
                        nat::unmap_port(port, protocol).await;
                        return;
                    }
                }
            }
        });
    }

    pub async fn start_host_via_relay(
        &mut self,
        relay_server: &str,
        token: Option<String>,
        privkey: RsaPrivateKey,
    ) -> Result<(Uuid, String)> {
        // Only another *relay* rendezvous is in the way: a direct listener
        // can keep running beside it.
        if self.live_host_placeholder(true).is_some() {
            self.add_toast(
                ToastLevel::Info,
                "Already hosting a session. Disconnect it before starting relay hosting."
                    .to_string(),
            );
            bail!("Already hosting a session");
        }

        let relay_token = token.unwrap_or_else(generate_relay_token);
        let chat_id = Uuid::new_v4();
        let route = self.relay_route(relay_server, &relay_token);
        let password = self.connection_password.clone();
        self.spawn_session(chat_id, "Relay hosting stopped", move |ch| async move {
            run_host_session_via_relay(
                &route,
                privkey,
                ch.to_app_tx,
                ch.from_app_rx,
                ch.file_rx,
                ch.confirm_rx,
                chat_id,
                password,
            )
            .await
        });
        self.meta_mut(chat_id).relay = Some(links::Rendezvous {
            server: relay_server.to_string(),
            token: relay_token.clone(),
            hosting: true,
        });
        self.insert_host_placeholder(
            chat_id,
            format!("Relay host via {}", relay_server),
            Transport::Relay,
        );

        self.is_hosting = true;
        self.add_toast(
            ToastLevel::Info,
            format!("Waiting for relay peer via {}", relay_server),
        );
        Ok((chat_id, relay_token))
    }

    /// Connect to a host
    pub async fn connect_to_host(
        &mut self,
        host: &str,
        port: u16,
        existing_chat_id: Option<Uuid>,
        privkey: RsaPrivateKey,
    ) -> Result<Uuid> {
        let chat_id = self
            .connect_to_host_candidates(vec![(host.to_string(), port)], existing_chat_id, privkey)
            .await?;
        // The address the user typed: what a later redial of this
        // conversation goes back to (`redial`).
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            chat.dial_address = Some(crate::util::format_host_port(host, port));
        }
        Ok(chat_id)
    }

    /// Dial a conversation's peer again at the address the user dialled to
    /// start it (`Chat::dial_address`), into the same conversation. A route,
    /// not trust: the handshake still checks the peer's key against the one
    /// this conversation holds, and a changed key is warned about as usual.
    pub async fn redial(&mut self, chat_id: Uuid, privkey: RsaPrivateKey) -> Result<Uuid> {
        let chat = self
            .chats
            .get(&chat_id)
            .ok_or_else(|| anyhow!("No such conversation"))?;
        let address = chat.dial_address.clone().ok_or_else(|| {
            anyhow!("This conversation has no address to dial — send them your invite link instead")
        })?;
        if let Some(fp) = chat.peer_fingerprint.as_deref() {
            if self.is_fingerprint_blocked(fp) {
                bail!("You blocked this contact — unblock them to connect");
            }
        }
        if self.is_connected(&chat_id) {
            return Ok(chat_id);
        }
        let (host, port) = crate::util::parse_host_port(&address, None)?;
        self.connect_to_host(&host, port, Some(chat_id), privkey)
            .await
    }

    /// Connect trying each `(host, port)` candidate in priority order; the chat
    /// is labeled after the first.
    pub async fn connect_to_host_candidates(
        &mut self,
        targets: Vec<(String, u16)>,
        existing_chat_id: Option<Uuid>,
        privkey: RsaPrivateKey,
    ) -> Result<Uuid> {
        self.dial_candidates(targets, None, existing_chat_id, privkey)
            .await
    }

    fn relay_route(&self, server: &str, token: &str) -> RelayRoute {
        RelayRoute {
            server: server.to_string(),
            token: token.to_string(),
            hide_address: self.config.hide_address_on_relay,
        }
    }

    /// Dial the direct candidates in order, falling back to `relay` only when none of them accepts a connection.
    async fn dial_candidates(
        &mut self,
        targets: Vec<(String, u16)>,
        relay: Option<RelayRoute>,
        existing_chat_id: Option<Uuid>,
        privkey: RsaPrivateKey,
    ) -> Result<Uuid> {
        let (host, port) = targets
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("No candidate addresses to connect to"))?;
        let chat_id = existing_chat_id.unwrap_or_else(Uuid::new_v4);
        tracing::info!(chat_id = %chat_id, host = %host, port = %port, candidates = %targets.len(), "connect_to_host called");

        let password = self.dial_password.clone();
        self.spawn_session(chat_id, "Connection failed", move |ch| async move {
            run_client_session_direct_or_relay(
                &targets,
                relay,
                privkey,
                ch.to_app_tx,
                ch.from_app_rx,
                ch.file_rx,
                ch.confirm_rx,
                chat_id,
                password,
            )
            .await
        });
        self.meta_mut(chat_id).outgoing = true;
        self.prepare_outgoing_chat(chat_id, format!("{}:{}", host, port), Transport::Direct);
        self.add_toast(ToastLevel::Info, format!("Connecting to {}:{}", host, port));
        Ok(chat_id)
    }

    pub async fn connect_via_relay(
        &mut self,
        relay_server: &str,
        token: &str,
        existing_chat_id: Option<Uuid>,
        privkey: RsaPrivateKey,
    ) -> Result<Uuid> {
        let chat_id = existing_chat_id.unwrap_or_else(Uuid::new_v4);
        let route = self.relay_route(relay_server, token);
        let rendezvous = links::Rendezvous {
            server: relay_server.to_string(),
            token: token.to_string(),
            hosting: false,
        };
        let password = self.dial_password.clone();
        self.spawn_session(chat_id, "Relay connection failed", move |ch| async move {
            run_client_session_via_relay(
                &route,
                privkey,
                ch.to_app_tx,
                ch.from_app_rx,
                ch.file_rx,
                ch.confirm_rx,
                chat_id,
                password,
            )
            .await
        });
        let meta = self.meta_mut(chat_id);
        meta.outgoing = true;
        meta.relay = Some(rendezvous);
        self.prepare_outgoing_chat(
            chat_id,
            format!("Relay via {}", relay_server),
            Transport::Relay,
        );
        self.add_toast(
            ToastLevel::Info,
            format!("Connecting via relay {}", relay_server),
        );
        Ok(chat_id)
    }

    /// The conversation an outgoing session will serve: created on first
    /// contact, otherwise given the dialled transport and reset sequences.
    fn prepare_outgoing_chat(&mut self, chat_id: Uuid, title: String, transport: Transport) {
        let chat = self
            .chats
            .entry(chat_id)
            .or_insert_with(|| Chat::new(chat_id, title, ChatKind::Dm, transport));
        chat.transport = transport;
        chat.reset_sequences();
    }

    fn insert_host_placeholder(&mut self, chat_id: Uuid, title: String, transport: Transport) {
        let mut chat = Chat::new(chat_id, title, ChatKind::Dm, transport);
        chat.is_host_placeholder = true;
        self.chats.insert(chat_id, chat);
    }

    /// A conversation with a live session to the peer holding `fingerprint`.
    fn live_chat_with_fingerprint(&self, fingerprint: &str) -> Option<Uuid> {
        self.chats
            .iter()
            .find(|(id, c)| {
                c.peer_fingerprint.as_deref() == Some(fingerprint) && self.sessions.contains_key(id)
            })
            .map(|(id, _)| *id)
    }

    /// Connect to a saved contact, reusing whatever already reaches them: a live
    /// session on its conversation, or with the same fingerprint elsewhere;
    /// otherwise dial (addresses, then relay) into its existing conversation.
    pub async fn connect_to_contact(
        &mut self,
        contact_id: Uuid,
        existing_chat_id: Option<Uuid>,
        privkey: &RsaPrivateKey,
    ) -> Result<Uuid> {
        let contact = self
            .contacts
            .get(&contact_id)
            .ok_or_else(|| anyhow!("Contact not found"))?
            .clone();
        if contact.trust_state == TrustState::Blocked {
            bail!(
                "{} is blocked — unblock the contact to reconnect",
                contact.name
            );
        }

        let mapped = self.contact_to_chat.get(&contact_id).copied();
        if let Some(mapped) = mapped.filter(|id| self.sessions.contains_key(id)) {
            tracing::debug!(%contact_id, chat = %mapped, "connect_to_contact: already connected");
            return Ok(mapped);
        }
        // Dialing again would replace a session that is working.
        if let Some(active) = contact
            .fingerprint
            .as_deref()
            .and_then(|fp| self.live_chat_with_fingerprint(fp))
        {
            tracing::info!(%contact_id, chat = %active, "Re-associating contact to its active chat by fingerprint");
            self.associate_contact_with_chat(contact_id, active);
            return Ok(active);
        }

        // Land in the contact's existing conversation: the mapping, else one
        // matched by fingerprint (an imported contact has no mapping yet).
        let target = mapped.or(existing_chat_id).or_else(|| {
            let fp = contact.fingerprint.as_deref()?;
            let found = self
                .chats
                .iter()
                .find(|(_, c)| c.peer_fingerprint.as_deref() == Some(fp) && !c.is_host_placeholder)
                .map(|(id, _)| *id)?;
            tracing::info!(
                contact = %contact_id,
                chat = %found,
                "reusing this contact's existing conversation (matched by fingerprint)"
            );
            Some(found)
        });

        // Unparsable candidates are dropped so they cannot block the relay.
        let candidates: Vec<(String, u16)> = contact
            .candidate_addresses()
            .iter()
            .filter_map(|a| Self::parse_address(a).ok())
            .collect();

        let relay = contact
            .relay_server
            .as_deref()
            .zip(contact.relay_token.as_deref())
            .map(|(server, token)| self.relay_route(server, token));
        // Dialling directly would show them the address the setting hides.
        let relay_only = relay.as_ref().is_some_and(|r| r.hide_address);
        let chat_id = if !candidates.is_empty() && !relay_only {
            tracing::info!(%contact_id, candidates = candidates.len(), relay = relay.is_some(), "Connecting to contact by address");
            // The relay rides along as the fallback: a saved address goes
            // stale when the peer changes networks (NET-12).
            self.dial_candidates(candidates, relay, target, privkey.clone())
                .await?
        } else if let (Some(server), Some(token)) = (&contact.relay_server, &contact.relay_token) {
            tracing::info!(%contact_id, relay = %server, "Connecting to contact via relay");
            self.connect_via_relay(server, token, target, privkey.clone())
                .await?
        } else {
            tracing::error!(%contact_id, "Contact has no address and no active session");
            bail!(
                "This contact has no address or relay token to dial. Ask them for a fresh invite link, or have them connect to you first."
            );
        };
        // The invite's fingerprint becomes what this session is *expected* to
        // present (CRYPTO-04). It is never trusted on that basis — an invite is
        // not verification — but a different key answering takes the warning
        // path instead of passing for an ordinary first use. Recording it after
        // the dial is safe: session events are only handled through `&mut
        // self`, which this call holds until it returns.
        if let Some(fingerprint) = contact.fingerprint.clone() {
            self.expected_fingerprints.insert(
                chat_id,
                ExpectedPeer {
                    contact_id,
                    contact_name: contact.name.clone(),
                    fingerprint,
                },
            );
        }
        self.associate_contact_with_chat(contact_id, chat_id);
        Ok(chat_id)
    }
}
