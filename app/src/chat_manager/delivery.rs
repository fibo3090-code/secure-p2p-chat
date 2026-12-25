//! What makes "sent" and "delivered" true: receipts that wait for the disk,
//! messages in flight that survive a cut or a restart, and resends the
//! receiving side recognises.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// A receipt owed to the peer for a message that is not on disk yet.
pub(super) struct HeldReceipt {
    session_id: Uuid,
    acked_seq: u64,
    /// Released once a save that includes this one has succeeded.
    ticket: u64,
}

/// Receipts waiting for the history to be written.
///
/// A receipt says "they have it". Sent on arrival it was only true until the
/// next save: an app killed in that window lost messages the sender saw as
/// delivered, and nobody ever sent them again.
#[derive(Default)]
pub(super) struct ReceiptLedger {
    held: Vec<HeldReceipt>,
    /// The last ticket given out; a snapshot carries it.
    issued: u64,
    /// The newest ticket that reached the disk, advanced by
    /// `HistoryFile::save_encrypted` from whatever thread writes.
    saved: Arc<AtomicU64>,
}

impl ChatManager {
    /// Acknowledge the peer's frame `acked_seq` once what it carried is on
    /// disk. Without a history key nothing is ever written, so there is
    /// nothing to wait for.
    pub(super) fn acknowledge_when_saved(&mut self, chat_id: Uuid, acked_seq: u64) {
        if self.history_key.is_none() {
            self.send_ack_for_chat(chat_id, acked_seq);
            return;
        }
        self.receipts.issued += 1;
        self.receipts.held.push(HeldReceipt {
            session_id: self.session_for_chat(chat_id),
            acked_seq,
            ticket: self.receipts.issued,
        });
    }

    /// Send the receipts whose messages have reached the disk.
    pub(super) fn release_saved_receipts(&mut self) {
        let saved = self.receipts.saved.load(Ordering::Acquire);
        let mut due = Vec::new();
        self.receipts.held.retain(|r| {
            let on_disk = r.ticket <= saved;
            if on_disk {
                due.push((r.session_id, r.acked_seq));
            }
            !on_disk
        });
        for (session_id, acked_seq) in due {
            if let Some(s) = self.sessions.get(&session_id) {
                let _ = s
                    .from_app_tx
                    .send(ProtocolMessage::Ack { acked_seq, seq: 0 });
            }
        }
    }

    /// Whether a peer is waiting for a receipt that needs a save first. A
    /// shell that saves rarely should not make them wait for its next turn.
    pub fn receipts_waiting_for_save(&self) -> bool {
        !self.receipts.held.is_empty()
    }

    /// The receipts dropped with a session: the peer sends those messages
    /// again, and they are recognised (see `Self::already_received`).
    pub(super) fn drop_receipts_for_session(&mut self, session_id: Uuid) {
        self.receipts.held.retain(|r| r.session_id != session_id);
    }

    /// What a snapshot taken now covers, for the writer to report back.
    pub(crate) fn receipt_mark(&self) -> (u64, Arc<AtomicU64>) {
        (self.receipts.issued, self.receipts.saved.clone())
    }

    /// Whether this text is one the conversation already holds: the peer sent
    /// it again because our receipt never reached them. Two different
    /// messages never share a timestamp (`Self::next_message_time`); a peer
    /// that stamps nothing sends zero, which identifies nothing.
    pub(super) fn already_received(chat: &Chat, text: &str, sent_at: u64) -> bool {
        sent_at != 0
            && chat.messages.iter().rev().any(|m| {
                !m.from_me
                    && m.sent_at == Some(sent_at)
                    && matches!(&m.content, MessageContent::Text { text: known } if known == text)
            })
    }

    /// The timestamp for a new message of ours: now, or just after the last
    /// one when two are written within a millisecond. It identifies the
    /// message on the wire, so it never repeats within a conversation.
    pub(super) fn next_message_time(chat: &Chat) -> chrono::DateTime<chrono::Utc> {
        let now = chrono::Utc::now();
        chat.messages
            .iter()
            .rev()
            .find(|m| m.from_me)
            .map(|m| m.timestamp + chrono::Duration::milliseconds(1))
            // A clock set back must not date every later message in the future.
            .filter(|next| *next > now && *next - now < chrono::Duration::seconds(1))
            .unwrap_or(now)
    }

    /// Whether sending again is right for this peer. An app too old to send
    /// receipts acknowledges nothing, and each message to it would be repeated
    /// on every reconnect. A peer that has never written to us may simply not
    /// have accepted us yet, and drops what it is sent until it does.
    fn resend_is_safe(chat: &Chat, never_heard: bool) -> bool {
        chat.peer_sends_receipts
            || chat.messages.iter().any(|m| m.delivered)
            || (never_heard && !chat.messages.iter().any(|m| !m.from_me))
    }

    /// Settle what a conversation sent and got no receipt for: texts go back
    /// to waiting for the peer's key, files are left as sent without
    /// confirmation. Returns how many texts will be sent again, and the names
    /// of the files.
    fn settle_unacknowledged(chat: &mut Chat, never_heard: bool) -> (usize, Vec<String>) {
        let resend = Self::resend_is_safe(chat, never_heard);
        let key = chat.peer_fingerprint.clone();
        let mut requeued = 0;
        let mut files = Vec::new();
        for m in chat.messages.iter_mut().filter(|m| m.awaiting_receipt) {
            m.awaiting_receipt = false;
            match &m.content {
                MessageContent::Text { .. } if resend && key.is_some() && !m.delivered => {
                    m.queued_for = key.clone();
                    requeued += 1;
                }
                MessageContent::Text { .. } => {}
                MessageContent::File { filename, .. } => files.push(filename.clone()),
            }
        }
        (requeued, files)
    }

    /// Texts sent on `session_id` that the peer never acknowledged go back to
    /// waiting for that peer's key, so the next session with the same key
    /// sends them again. Called as the session ends, before its bookkeeping is
    /// dropped. The receiving side drops a repeat of what it already has.
    pub(super) fn requeue_unacknowledged(&mut self, session_id: Uuid) -> (usize, Vec<String>) {
        let never_heard = !self.heard_from.contains(&session_id);
        let chat_id = self.chat_for_session(session_id);
        self.chats
            .get_mut(&chat_id)
            .map(|chat| Self::settle_unacknowledged(chat, never_heard))
            .unwrap_or_default()
    }

    /// After loading a history: whatever was in flight when the app last
    /// closed belongs to a session that is gone.
    pub(crate) fn settle_messages_from_last_run(&mut self) {
        for chat in self.chats.values_mut() {
            // A file still being sent then was cut short; one fully sent and
            // unconfirmed cannot be told apart, and "not received" is the
            // side that costs a resend rather than a file.
            for m in chat.messages.iter_mut() {
                if m.awaiting_receipt && matches!(m.content, MessageContent::File { .. }) {
                    m.failed = true;
                }
            }
            let (requeued, _) = Self::settle_unacknowledged(chat, true);
            if requeued > 0 {
                tracing::info!(chat = %chat.id, requeued, "messages in flight at the last exit will be sent again");
            }
        }
    }

    /// The sending of a file was cut short: its bubble must not read "sent".
    pub(super) fn mark_file_failed(&mut self, chat_id: Uuid, message_id: Uuid) {
        if let Some(m) = self
            .chats
            .get_mut(&chat_id)
            .and_then(|c| c.messages.iter_mut().find(|m| m.id == message_id))
        {
            m.awaiting_receipt = false;
            m.failed = true;
        }
    }

    /// The offers complete on disk in `chat_id` that the user has not answered
    /// yet, so a snapshot keeps them.
    pub(crate) fn held_offers_of(&self, chat_id: Uuid) -> Vec<HeldOffer> {
        let mut held: Vec<HeldOffer> = self
            .pending_file_end
            .keys()
            .filter_map(|id| {
                let t = self.active_transfers.get(id)?;
                let spool = self.incoming_files.get(id)?.spool_path().to_path_buf();
                (t.chat_id == chat_id).then(|| HeldOffer {
                    filename: t.filename.clone(),
                    size: t.size,
                    spool,
                })
            })
            .collect();
        held.sort_by(|a, b| a.spool.cmp(&b.spool));
        held
    }

    /// Offers received in full before the app last closed go back in front of
    /// the user. They used to be swept from the disk at the next launch, with
    /// neither side told.
    pub(crate) fn restore_held_offers(&mut self) {
        let offers: Vec<(Uuid, HeldOffer)> = self
            .chats
            .values_mut()
            .flat_map(|c| {
                let id = c.id;
                std::mem::take(&mut c.held_offers)
                    .into_iter()
                    .map(move |o| (id, o))
            })
            .collect();
        for (chat_id, offer) in offers {
            let dir = offer.spool.parent().unwrap_or(Path::new("")).to_path_buf();
            // Already an offer (the history was loaded twice).
            if self
                .incoming_files
                .values()
                .any(|f| f.spool_path() == offer.spool)
            {
                continue;
            }
            let incoming =
                match IncomingFileSync::resume(&dir, &offer.filename, offer.size, &offer.spool) {
                    Ok(incoming) => incoming,
                    Err(e) => {
                        tracing::warn!(error = %e, "a held file offer could not be restored");
                        self.add_toast(
                            ToastLevel::Warning,
                            format!(
                                "A file waiting for your answer is no longer there: {}",
                                offer.filename
                            ),
                        );
                        continue;
                    }
                };
            let id = Uuid::new_v4();
            let spool = spool::Spool::new(incoming, 0);
            self.incoming_files.insert(id, Arc::new(spool));
            // The session that carried it is gone: no receipt can be sent.
            self.pending_file_end.insert(id, None);
            self.active_transfers.insert(
                id,
                FileTransferState {
                    id,
                    chat_id,
                    filename: offer.filename,
                    size: offer.size,
                    received: offer.size,
                    status: TransferStatus::AwaitingAcceptance,
                    seq: 0,
                    direction: TransferDirection::Incoming,
                },
            );
        }
    }
}
