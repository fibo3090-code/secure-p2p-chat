//! Text messaging: chunked send and reassembly of large messages, typing
//! indicators and notification previews.

use super::*;

pub(super) struct IncomingTextMessage {
    pub(super) timestamp_millis: u64,
    pub(super) parts: Vec<Option<String>>,
    pub(super) updated_at: std::time::Instant,
    /// When the first chunk arrived. The idle timeout alone restarts with
    /// every chunk, so a trickle kept a buffer alive forever (APP-09).
    pub(super) started_at: std::time::Instant,
    /// Bytes held in `parts`, for the budgets below.
    pub(super) bytes: usize,
}

/// Partial large-message bytes one conversation may hold. One maximum-size
/// message (`MAX_TEXT_CHUNKS` × `TEXT_CHUNK_BYTES`, about 24 MiB) fits; the 16
/// partial-message slots alone allowed ~384 MiB (APP-09).
pub(super) const MAX_PARTIAL_TEXT_BYTES_PER_CHAT: usize = 32 * 1024 * 1024;

/// The same, across every conversation.
pub(super) const MAX_PARTIAL_TEXT_BYTES_TOTAL: usize = 64 * 1024 * 1024;

/// Messages a conversation may hold for an offline peer. Generous for a person
/// typing; a bound so a script driving the UI cannot grow the history without
/// limit.
pub const MAX_QUEUED_MESSAGES_PER_CHAT: usize = 500;

/// Text bytes a conversation may hold for an offline peer, all waiting
/// messages together. The count alone allowed 500 × ~24 MiB: that is history
/// on disk and in memory, and a backlog no reconnect should have to push.
pub const MAX_QUEUED_BYTES_PER_CHAT: usize = 32 * 1024 * 1024;

/// What [`ChatManager::send_or_queue`] did with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// Handed to the live session.
    Sent,
    /// Kept in the conversation, to be sent when the peer is back.
    Queued,
}

/// A message's timestamp as it travels: what tells a resend from a new message.
fn wire_time(written_at: chrono::DateTime<chrono::Utc>) -> u64 {
    u64::try_from(written_at.timestamp_millis()).unwrap_or(0)
}

/// Longest a large message may take to arrive, however steadily it trickles.
pub(super) const INCOMING_TEXT_MAX_AGE: Duration = Duration::from_secs(600);

impl ChatManager {
    pub(super) fn build_text_protocol_messages(
        send_seq: &mut u64,
        text: &str,
        timestamp: u64,
    ) -> Result<Vec<ProtocolMessage>> {
        if text.len() <= crate::MAX_TEXT_MESSAGE_BYTES {
            *send_seq += 1;
            return Ok(vec![ProtocolMessage::Text {
                text: text.to_string(),
                timestamp,
                seq: *send_seq,
            }]);
        }

        let chunks = Self::split_text_chunks(text, crate::TEXT_CHUNK_BYTES);
        if chunks.is_empty() {
            bail!("Message is empty");
        }

        let message_id = Uuid::new_v4();
        let total_chunks = u32::try_from(chunks.len())
            .map_err(|_| anyhow!("Message is too large to chunk safely"))?;
        // Mirror the receiver's decode cap, so the user gets an error instead of
        // a message the peer silently drops.
        if total_chunks > crate::MAX_TEXT_CHUNKS {
            bail!(
                "Message is too large to send (would need {} chunks, max {})",
                total_chunks,
                crate::MAX_TEXT_CHUNKS
            );
        }
        let mut messages = Vec::with_capacity(chunks.len());

        for (chunk_index, text_part) in chunks.into_iter().enumerate() {
            *send_seq += 1;
            messages.push(ProtocolMessage::TextChunk {
                message_id,
                chunk_index: chunk_index as u32,
                total_chunks,
                text_part,
                timestamp,
                seq: *send_seq,
            });
        }

        Ok(messages)
    }

    fn split_text_chunks(text: &str, max_bytes: usize) -> Vec<String> {
        debug_assert!(max_bytes > 0);

        let mut chunks = Vec::new();
        let mut current = String::new();
        let mut current_bytes = 0usize;

        for ch in text.chars() {
            let ch_bytes = ch.len_utf8();
            if current_bytes > 0 && current_bytes + ch_bytes > max_bytes {
                chunks.push(std::mem::take(&mut current));
                current_bytes = 0;
            }
            current.push(ch);
            current_bytes += ch_bytes;
        }

        if !current.is_empty() {
            chunks.push(current);
        }

        chunks
    }

    pub(super) fn cleanup_stale_incoming_text_messages(&mut self) {
        const INCOMING_TEXT_TIMEOUT: Duration = Duration::from_secs(120);

        let now = std::time::Instant::now();
        let before = self.incoming_text_messages.len();
        self.incoming_text_messages.retain(|_, pending| {
            now.duration_since(pending.updated_at) < INCOMING_TEXT_TIMEOUT
                && now.duration_since(pending.started_at) < INCOMING_TEXT_MAX_AGE
        });
        for _ in self.incoming_text_messages.len()..before {
            self.add_toast(
                ToastLevel::Warning,
                "A large incoming message could not be completed and was discarded.".to_string(),
            );
        }
    }

    pub(super) fn register_incoming_text_chunk(
        &mut self,
        chat_id: Uuid,
        message_id: Uuid,
        chunk_index: u32,
        total_chunks: u32,
        text_part: String,
        timestamp_millis: u64,
    ) -> Result<Option<(String, chrono::DateTime<chrono::Utc>)>> {
        // Defence in depth: the decoder caps `total_chunks` too, but this buffer
        // must never pre-allocate unboundedly however it is reached.
        if total_chunks == 0 || total_chunks > crate::MAX_TEXT_CHUNKS {
            bail!("Invalid chunk count for large text message");
        }
        let key = (chat_id, message_id);
        // Bound partial messages per chat, so a peer cannot pin memory with
        // buffers it never completes.
        if !self.incoming_text_messages.contains_key(&key) {
            let in_flight = self
                .incoming_text_messages
                .keys()
                .filter(|(c, _)| *c == chat_id)
                .count();
            if in_flight >= crate::MAX_CONCURRENT_PARTIAL_TEXT_PER_CHAT {
                bail!("Too many concurrent large messages in flight for this chat");
            }
        }
        // Byte budgets, before anything is stored: a chunk that would cross
        // one drops the message it belongs to, so it cannot be held open.
        let replaced = self
            .incoming_text_messages
            .get(&key)
            .and_then(|m| m.parts.get(chunk_index as usize))
            .and_then(|p| p.as_ref())
            .map_or(0, String::len);
        let (in_chat, in_total) = self.incoming_text_messages.iter().fold(
            (0usize, 0usize),
            |(chat, total), ((c, _), m)| {
                (
                    chat + if *c == chat_id { m.bytes } else { 0 },
                    total + m.bytes,
                )
            },
        );
        let grows = text_part.len().saturating_sub(replaced);
        if in_chat + grows > MAX_PARTIAL_TEXT_BYTES_PER_CHAT
            || in_total + grows > MAX_PARTIAL_TEXT_BYTES_TOTAL
        {
            self.incoming_text_messages.remove(&key);
            bail!("Large incoming messages are using too much memory; this one was dropped");
        }
        let now = std::time::Instant::now();
        let entry = self
            .incoming_text_messages
            .entry(key)
            .or_insert_with(|| IncomingTextMessage {
                timestamp_millis,
                parts: vec![None; total_chunks as usize],
                updated_at: now,
                started_at: now,
                bytes: 0,
            });

        if entry.parts.len() != total_chunks as usize {
            bail!("Chunk count mismatch for large text message");
        }

        let index = chunk_index as usize;
        if index >= entry.parts.len() {
            bail!("Chunk index out of bounds for large text message");
        }

        entry.timestamp_millis = timestamp_millis;
        entry.updated_at = now;
        entry.bytes = entry.bytes - replaced + text_part.len();
        entry.parts[index] = Some(text_part);

        if entry.parts.iter().all(Option::is_some) {
            let parts = self
                .incoming_text_messages
                .remove(&(chat_id, message_id))
                .ok_or_else(|| anyhow!("Large text message disappeared during reassembly"))?
                .parts;
            let text = parts
                .into_iter()
                .collect::<Option<Vec<String>>>()
                .ok_or_else(|| anyhow!("Large text message reassembly failed"))?
                .join("");
            let timestamp =
                chrono::DateTime::<chrono::Utc>::from_timestamp_millis(timestamp_millis as i64)
                    .unwrap_or_else(chrono::Utc::now);
            return Ok(Some((text, timestamp)));
        }

        Ok(None)
    }

    pub(super) fn preview_text_for_notification(text: &str) -> String {
        const MAX_PREVIEW_CHARS: usize = 50;
        let truncated: String = text.chars().take(MAX_PREVIEW_CHARS).collect();
        if text.chars().count() > MAX_PREVIEW_CHARS {
            format!("{}...", truncated)
        } else {
            truncated
        }
    }

    /// Send a text message over the chat's active session.
    pub fn send_message(&mut self, chat_id: Uuid, text: String) -> Result<()> {
        tracing::debug!(
            "send_message called for chat_id={}, len(text)={} chars",
            chat_id,
            text.len()
        );

        // Refused here, not trusted to every front-end: a blank message showed
        // up as an empty bubble on both ends.
        if text.trim().is_empty() {
            bail!("Nothing to send — the message is empty.");
        }

        // An incoming chat on the host is served by a differently-keyed session.
        let actual_session_chat_id = self.session_for_chat(chat_id);

        let has_session = self.chats.contains_key(&chat_id)
            && self.sessions.contains_key(&actual_session_chat_id);

        if !has_session {
            // A confirmed conversation without a session means the peer
            // dropped; saying "connecting" would hide why the send failed.
            let was_established = self
                .chats
                .get(&chat_id)
                .is_some_and(|c| c.peer_fingerprint.is_some());
            tracing::warn!(
                "No active session for 1:1 chat {} (mapped to {}); established={}",
                chat_id,
                actual_session_chat_id,
                was_established,
            );
            // MUST be an error, not toast-and-Ok: a front-end reads Ok as "sent"
            // and clears the composer, destroying the user's text.
            if was_established {
                bail!(
                    "Not delivered: the peer is disconnected. Reconnect (or ask them to) and try again."
                );
            }
            bail!("Not connected yet — wait for the connection before sending.");
        }

        let message_id = Uuid::new_v4();
        let written_at = self
            .chats
            .get(&chat_id)
            .map(Self::next_message_time)
            .unwrap_or_else(chrono::Utc::now);
        self.transmit_text(
            actual_session_chat_id,
            chat_id,
            message_id,
            &text,
            wire_time(written_at),
        )?;
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            chat.messages.push(Message {
                timestamp: written_at,
                awaiting_receipt: true,
                ..Message::sent(message_id, MessageContent::Text { text })
            });
        }
        Ok(())
    }

    /// Hand one text to `session_id`'s control lane and register it for its
    /// delivery receipt. The message row itself is the caller's.
    fn transmit_text(
        &mut self,
        session_id: Uuid,
        chat_id: Uuid,
        message_id: Uuid,
        text: &str,
        timestamp_millis: u64,
    ) -> Result<()> {
        let session = self
            .sessions
            .get(&session_id)
            .ok_or_else(|| anyhow::anyhow!("Session should exist but was not found"))?;
        let chat = self
            .chats
            .get_mut(&chat_id)
            .ok_or_else(|| anyhow::anyhow!("Chat not found for sending message"))?;

        let messages =
            Self::build_text_protocol_messages(&mut chat.send_seq, text, timestamp_millis)?;
        for msg in messages {
            if let Err(e) = session.from_app_tx.send(msg) {
                tracing::error!("Failed to send message to chat {}: {}", chat_id, e);
                return Err(e.into());
            }
        }

        // Delivery receipt: TextSendComplete reports this message's wire seq
        // (frames drain FIFO per session); the peer's Ack for it marks delivery.
        self.pending_text_sends
            .entry(session_id)
            .or_default()
            .push_back((chat_id, message_id));
        Ok(())
    }

    /// Send now if the conversation's session is verified and running,
    /// otherwise keep the message in the conversation as *queued* and send it
    /// when the same peer is back ([`Self::flush_queued_messages`]).
    ///
    /// Queuing is only for a conversation with a verified peer: the message is
    /// bound to that key, and a conversation that never had one has nobody to
    /// hold it for (that is still an error, as [`Self::send_message`] says).
    /// What the desktop composer calls — a peer going offline no longer takes
    /// the user's ability to write with it.
    pub fn send_or_queue(&mut self, chat_id: Uuid, text: String) -> Result<SendOutcome> {
        if text.trim().is_empty() {
            bail!("Nothing to send — the message is empty.");
        }
        let session = self.session_for_chat(chat_id);
        if self.sessions.contains_key(&session) && self.ready_sessions.contains(&session) {
            self.send_message(chat_id, text)?;
            return Ok(SendOutcome::Sent);
        }

        let Some(chat) = self.chats.get(&chat_id) else {
            bail!("Not connected: no such conversation.");
        };
        let Some(fingerprint) = chat.peer_fingerprint.clone() else {
            bail!("Not connected yet — wait for the connection before sending.");
        };
        if self.is_fingerprint_blocked(&fingerprint) {
            bail!("You blocked this contact. Unblock them to write to them.");
        }
        let (waiting, waiting_bytes) =
            chat.messages
                .iter()
                .filter(|m| m.is_queued())
                .fold((0usize, 0usize), |(n, b), m| match &m.content {
                    MessageContent::Text { text } => (n + 1, b + text.len()),
                    _ => (n + 1, b),
                });
        if waiting_bytes + text.len() > MAX_QUEUED_BYTES_PER_CHAT {
            bail!(
                "Too much is already waiting for this peer ({} MiB at most). Wait until they reconnect.",
                MAX_QUEUED_BYTES_PER_CHAT / (1024 * 1024)
            );
        }
        if waiting >= MAX_QUEUED_MESSAGES_PER_CHAT {
            bail!(
                "{} messages are already waiting for this peer. Wait until they reconnect.",
                waiting
            );
        }
        // Refuse now what could never be sent later (the chunk ceiling), rather
        // than keep a message that fails on every reconnect.
        Self::build_text_protocol_messages(&mut 0, &text, 0)?;

        let chat = self
            .chats
            .get_mut(&chat_id)
            .ok_or_else(|| anyhow!("Chat not found for sending message"))?;
        chat.messages.push(Message {
            timestamp: Self::next_message_time(chat),
            ..Message::queued(Uuid::new_v4(), MessageContent::Text { text }, fingerprint)
        });
        Ok(SendOutcome::Queued)
    }

    /// Send, in the order they were written, the queued messages of the
    /// conversation `session_id` serves — those written to the key this
    /// session was verified with. Any written to a *different* key (the peer's
    /// key changed and the user accepted the new one) stay queued until the
    /// user sends them on purpose ([`Self::send_queued_message`]). Returns how
    /// many were sent.
    pub(super) fn flush_queued_messages(&mut self, session_id: Uuid) -> usize {
        let chat_id = self.chat_for_session(session_id);
        let Some(chat) = self.chats.get(&chat_id) else {
            return 0;
        };
        let Some(key) = chat.peer_fingerprint.clone() else {
            return 0;
        };
        // Ids only: each body is copied when its turn comes, so a backlog is
        // never held twice over in memory.
        let mut matching = Vec::new();
        let mut held = 0usize;
        for m in &chat.messages {
            match (&m.queued_for, &m.content) {
                (Some(fp), MessageContent::Text { .. }) if *fp == key => matching.push(m.id),
                (Some(_), _) => held += 1,
                _ => {}
            }
        }

        let mut sent = 0usize;
        for message_id in matching {
            let Some((text, written_at)) = self
                .chats
                .get(&chat_id)
                .and_then(|c| c.messages.iter().find(|m| m.id == message_id))
                .and_then(|m| match &m.content {
                    MessageContent::Text { text } => Some((text.clone(), m.timestamp)),
                    _ => None,
                })
            else {
                continue;
            };
            let sent_at = wire_time(written_at);
            if let Err(e) = self.transmit_text(session_id, chat_id, message_id, &text, sent_at) {
                // The rest stay queued for the next session, in order.
                tracing::warn!(%chat_id, "Stopped sending queued messages: {e}");
                break;
            }
            self.mark_sent(chat_id, message_id);
            sent += 1;
        }

        if sent > 0 {
            self.add_toast(
                ToastLevel::Success,
                if sent == 1 {
                    "Sent 1 message written while offline".to_string()
                } else {
                    format!("Sent {} messages written while offline", sent)
                },
            );
        }
        if held > 0 {
            self.add_toast(
                ToastLevel::Warning,
                format!(
                    "{} message{} written before this peer's safety key changed {} not sent. Open the conversation to send or delete {}.",
                    held,
                    if held == 1 { "" } else { "s" },
                    if held == 1 { "was" } else { "were" },
                    if held == 1 { "it" } else { "them" },
                ),
            );
        }
        sent
    }

    /// Send one queued message now — the explicit choice for a message held
    /// because the peer's key changed since it was written. Needs a verified,
    /// running session.
    pub fn send_queued_message(&mut self, chat_id: Uuid, message_id: Uuid) -> Result<()> {
        let session = self.session_for_chat(chat_id);
        if !(self.sessions.contains_key(&session) && self.ready_sessions.contains(&session)) {
            bail!("Not connected — the message will be sent when they reconnect.");
        }
        let (text, written_at) = self
            .chats
            .get(&chat_id)
            .and_then(|c| c.messages.iter().find(|m| m.id == message_id))
            .and_then(|m| match (&m.queued_for, &m.content) {
                (Some(_), MessageContent::Text { text }) => Some((text.clone(), m.timestamp)),
                _ => None,
            })
            .ok_or_else(|| anyhow!("That message is not waiting to be sent."))?;
        self.transmit_text(session, chat_id, message_id, &text, wire_time(written_at))?;
        self.mark_sent(chat_id, message_id);
        Ok(())
    }

    /// Delete a message that is still waiting to be sent. A message that has
    /// left this device cannot be taken back, so only a queued one qualifies.
    pub fn discard_queued_message(&mut self, chat_id: Uuid, message_id: Uuid) -> Result<()> {
        let chat = self
            .chats
            .get_mut(&chat_id)
            .ok_or_else(|| anyhow!("No such conversation"))?;
        let at = chat
            .messages
            .iter()
            .position(|m| m.id == message_id && m.is_queued())
            .ok_or_else(|| anyhow!("That message is not waiting to be sent."))?;
        chat.messages.remove(at);
        // `read_count` counts from the front; keep it on the same messages.
        if chat.read_count > at {
            chat.read_count -= 1;
        }
        Ok(())
    }

    fn mark_sent(&mut self, chat_id: Uuid, message_id: Uuid) {
        if let Some(m) = self
            .chats
            .get_mut(&chat_id)
            .and_then(|c| c.messages.iter_mut().find(|m| m.id == message_id))
        {
            m.queued_for = None;
            m.awaiting_receipt = true;
        }
    }

    /// Send a typing-start indicator.
    pub fn send_typing_start(&mut self, chat_id: Uuid) -> Result<()> {
        self.send_typing(chat_id, true)
    }

    /// Send a typing-stop indicator.
    pub fn send_typing_stop(&mut self, chat_id: Uuid) -> Result<()> {
        self.send_typing(chat_id, false)
    }

    fn send_typing(&mut self, chat_id: Uuid, typing: bool) -> Result<()> {
        if !self.config.enable_typing_indicators {
            return Ok(());
        }
        let session = self
            .sessions
            .get(&self.session_for_chat(chat_id))
            .ok_or_else(|| anyhow::anyhow!("Session not found"))?;
        let chat = self
            .chats
            .get_mut(&chat_id)
            .ok_or_else(|| anyhow::anyhow!("Chat not found"))?;
        chat.send_seq += 1;
        let seq = chat.send_seq;
        session.from_app_tx.send(if typing {
            ProtocolMessage::TypingStart { seq }
        } else {
            ProtocolMessage::TypingStop { seq }
        })?;
        Ok(())
    }
}
