//! Client-side Party manager: owns the connections to community servers (one
//! background task each), and the per-server state the UIs render, updated by
//! `poll_events` from the UI loop.
//!
//! The server does not echo a sender's own broadcast, so outgoing posts are
//! shown optimistically and tracked in `awaiting` until the server's ordered
//! `MessagePosted` / `ActionFailed` reply confirms or retracts them.
//!
//! Durable history is requested once per thread when the *channel list*
//! arrives, not on `Joined` (the pipelined `Join` → `ListChannels` →
//! `ListMembers` answers `Joined` first, while the list is still empty). Only
//! the newest page: loading a busy channel from its first message took a poll
//! per 200 messages and showed the oldest first. Earlier ones come when the
//! reader asks ([`PartyManager::fetch_earlier`]). A server that does not know
//! [`NEWEST_PAGE`] is paged from the start, as before.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use messenger_core::party::{
    blob_hash, dm_thread_id, history_page_may_continue, AuditEntry, ChannelInfo, ChannelKind,
    Envelope, FileEntry, FileMeta, FilePermissions, MemberInfo, MessagePayload, PartyRequest,
    PartyResponse, QuotaInfo, Role, TrustTier, UploadTarget, MAX_HISTORY_BATCH,
    MAX_INLINE_FILE_BYTES, MAX_PARTY_FILE_BYTES, NEWEST_PAGE, PARTY_CHUNK_BYTES,
    UNKNOWN_FILE_ERROR,
};
use messenger_core::util::{current_timestamp_millis, parse_host_port};
use rsa::PrivateKey as RsaPrivateKey;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

/// The smallest upload chunk the client will use, whatever the server asks for.
const MIN_UPLOAD_CHUNK_BYTES: usize = 16 * 1024;

/// Ceiling on reaching a community server: TCP connect plus the handshake.
pub const PARTY_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

const FILE_IN_DOUBT: &str = "The connection dropped while a file was being shared. Share it again if it is missing from the conversation.";

const HASH_MISMATCH: &str =
    "The server sent a file that does not match the one that was requested. It was not saved.";

/// What happened when the client tried to join a community server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartyJoinOutcome {
    /// The server's identity matched the pinned/confirmed one, the credentials
    /// were sent, and the join is in flight (watch `PartyServerConn::status`).
    Joining {
        server_id: Uuid,
        fingerprint: String,
    },
    /// First contact with this address: nothing was sent. Show the fingerprint
    /// for an out-of-band check against the one the server prints at startup,
    /// then call again with it as `expected_fingerprint`. `sas` is diagnostic
    /// only — the operator never sees it.
    NeedsVerification { fingerprint: String, sas: String },
}

/// The result of [`PartyManager::dial`].
pub enum PartyDial {
    Verified(Box<VerifiedParty>),
    NeedsVerification { fingerprint: String, sas: String },
}

/// A handshaken connection whose fingerprint matched the verified one. Only
/// [`PartyManager::dial`] makes one and only [`PartyManager::attach`] consumes it.
pub struct VerifiedParty {
    client: messenger_core::party::PartyClient<tokio::net::TcpStream>,
    fingerprint: String,
}

impl std::fmt::Debug for VerifiedParty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifiedParty")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// Connection lifecycle status for a joined server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PartyStatus {
    Connecting,
    Joined,
    Rejected(String),
    Disconnected,
}

/// Internal events delivered from the connection task to the manager.
enum Incoming {
    Response(PartyResponse),
    Disconnected,
}

/// A request whose reply is still awaited. Replies arrive in request order on
/// one connection, and that order is the only correlation available.
enum AwaitingReply {
    /// Answered by `MessagePosted`/`ActionFailed`. `shown` is the optimistic
    /// copy on screen (`None` for a share, which shows nothing).
    Send {
        thread: Uuid,
        shown: Option<Envelope>,
    },
    /// A chunked-upload offer (answered by `UploadReady`/`ActionFailed`),
    /// holding the bytes to stream once accepted.
    UploadOffer {
        thread: Uuid,
        shown: Envelope,
        data: Vec<u8>,
    },
}

/// A text that was on its way when the connection dropped: stored or not, only
/// the server knows.
struct InDoubt {
    thread: Uuid,
    shown: Envelope,
    /// The thread's confirmed messages at that moment. A stored copy of
    /// `shown` is one of ours, with the same content, that is not among them.
    known: HashSet<u64>,
}

/// A connection that has been silent this long is asked for something, so a
/// dead one is told from a quiet community: without it the app went on saying
/// "connected", and posts went nowhere, until TCP gave up.
const PROBE_AFTER_SILENCE: std::time::Duration = std::time::Duration::from_secs(20);

/// How long the question may stay unanswered, with nothing sent meanwhile
/// either (a large upload queues ahead of it).
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);

/// The same while a file is coming in: one frame of it can take minutes on a
/// slow line, and shows no progress until it is complete.
const PROBE_TIMEOUT_DOWNLOADING: std::time::Duration = std::time::Duration::from_secs(240);

/// What tells a live connection from a dead one.
struct Pulse {
    /// The last time the server was heard from, or a request got out.
    last_sign: std::time::Instant,
    /// Requests written to the socket, counted by the sending pump.
    written: Arc<AtomicU64>,
    written_seen: u64,
    /// When the unanswered probe was sent.
    probed: Option<std::time::Instant>,
    /// Ends both pumps at once, even one stuck in a write.
    pumps: Option<tokio::task::AbortHandle>,
}

impl Pulse {
    fn new(pumps: Option<Pumps>) -> Self {
        let (written, handle) = match pumps {
            Some(p) => (p.written, Some(p.task)),
            None => (Arc::default(), None),
        };
        Self {
            last_sign: std::time::Instant::now(),
            written,
            written_seen: 0,
            probed: None,
            pumps: handle,
        }
    }
}

impl Drop for Pulse {
    /// A replaced or removed connection must not keep its socket: a pump stuck
    /// writing to a dead one would hold it until TCP gave up.
    fn drop(&mut self) {
        if let Some(pumps) = &self.pumps {
            pumps.abort();
        }
    }
}

struct Pumps {
    task: tokio::task::AbortHandle,
    written: Arc<AtomicU64>,
}

/// A chunked download in progress.
struct ChunkedDownload {
    data: Vec<u8>,
    tx: oneshot::Sender<Result<Vec<u8>, String>>,
}

/// Per-server connection state shown in the Party tab.
pub struct PartyServerConn {
    pub address: String,
    /// Kept so the UI can offer one-click rejoin.
    pub username: String,
    pub server_name: String,
    pub server_fingerprint: String,
    pub member_id: Option<Uuid>,
    pub status: PartyStatus,
    pub channels: Vec<ChannelInfo>,
    pub members: Vec<MemberInfo>,
    /// Per-thread message history (delivery order).
    pub messages: HashMap<Uuid, Vec<Envelope>>,
    /// The most recent server error, shown until superseded.
    pub last_error: Option<String>,
    /// The most recent successful governance action, for a confirmation toast.
    pub last_notice: Option<String>,
    /// Files this member may see (Drive panel), refreshed by `ListFiles`.
    pub files: Vec<FileEntry>,
    /// This member's storage usage, refreshed by `FetchQuota`.
    pub quota: Option<QuotaInfo>,
    /// The server's audit log, newest first (admins only).
    pub audit: Vec<AuditEntry>,
    /// Who is banned, once asked for and answered (admins only).
    pub banned: Option<Vec<MemberInfo>>,
    /// How many messages on screen were deleted since, so a shell can tell that
    /// a thread changed although it is no longer nor shorter.
    pub deletions_seen: u64,
    /// Threads whose history was already requested on this connection.
    history_requested: HashSet<Uuid>,
    /// History requests not answered yet, oldest first. `History` does not say
    /// what it answers; the server answers in order.
    history_asks: VecDeque<HistoryAsk>,
    /// Threads known to hold nothing older than what is loaded.
    history_exhausted: HashSet<Uuid>,
    /// Requests answered by `MessagePosted`/`ActionFailed`/`UploadReady`, in
    /// send order — shares included, or their reply would hit the next send.
    /// The on-screen row is found by value (an unconfirmed seq-0 envelope equal
    /// to `shown`), never by index: a history page re-sorts the thread.
    awaiting: VecDeque<AwaitingReply>,
    /// Texts from before a reconnect whose fate is settled once every history
    /// request has been answered (see [`Self::settle_in_doubt`]).
    in_doubt: Vec<InDoubt>,
    pulse: Pulse,
    outgoing_tx: mpsc::UnboundedSender<PartyRequest>,
    incoming_rx: mpsc::UnboundedReceiver<Incoming>,
    /// Chunked downloads in progress, keyed by content hash.
    chunked_downloads: HashMap<String, ChunkedDownload>,
    /// Single-frame downloads awaiting `FileData`, keyed by content hash.
    /// `UNKNOWN_FILE_ERROR` (not hash-correlated) or a disconnect fails them all.
    pending_downloads: HashMap<String, oneshot::Sender<Result<Vec<u8>, String>>>,
    /// The password this connection joined with, so a dropped connection can
    /// rejoin on its own (a shell may also keep it, sealed, for the next
    /// launch: see [`PartyServerConn::password_to_remember`]).
    /// Without it a server restart left every member "Disconnected" until each
    /// one typed the password again.
    rejoin_password: Option<String>,
    /// Whether `rejoin_password` can be sent again. Not after a refusal, and
    /// not when it was the one-time owner claim token: the server consumed it,
    /// so the owner has to type the community password next time.
    rejoin_known: bool,
    /// `rejoin_password` came from memory — it got us in before (a
    /// reconnect, a launch rejoin or an empty password field filled from the
    /// saved list) — or a member list after joining with it settled that it
    /// is not the one-time claim token. So: never forgotten for its shape
    /// (deciding by shape alone forgot a real 32-hex-character password after
    /// every join), and a refusal of it means the *saved* password went bad —
    /// whereas a refusal of a password typed by hand leaves the saved one be.
    password_proven: bool,
    /// This server accepted us before — on this connection, the one it
    /// replaced, or (for a community from the saved list) on an earlier
    /// launch. Only such a connection is rejoined on its own: a first join
    /// that never got in (a typo'd address, a wrong password) is not.
    was_joined: bool,
    /// Automatic reconnection after a drop (see [`PartyManager::due_reconnects`]).
    reconnect: ReconnectState,
}

/// A `History` request waiting for its page.
#[derive(Debug)]
struct HistoryAsk {
    thread: Uuid,
    dm_peer: Option<Uuid>,
    /// The page holds what comes after this message.
    since: u64,
    want: HistoryWant,
}

#[derive(Debug)]
enum HistoryWant {
    /// The newest page: what a thread opens on.
    Newest,
    /// Everything after a message, page by page, from a server that does not
    /// know [`NEWEST_PAGE`].
    Onward,
    /// The page that ends just before message `before`. `got` holds its start
    /// while the rest is fetched (a page can be cut for size), so the thread
    /// never shows a gap.
    Before { before: u64, got: Vec<Envelope> },
}

/// Backoff bookkeeping for one dropped connection.
#[derive(Debug, Default, Clone)]
struct ReconnectState {
    /// Failed attempts since the connection was last joined.
    attempts: u32,
    /// When the next attempt may start; `None` = not scheduled.
    next_at: Option<std::time::Instant>,
    /// A dial is running; do not start another.
    in_flight: bool,
}

/// The server's one-time owner claim token is 32 lowercase hex characters
/// (`new_owner_claim_token`). Joining with it works once.
fn looks_like_claim_token(password: &str) -> bool {
    password.len() == 32
        && password
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Joined as the Owner with something shaped like the claim token: the
/// server spent it, so it must not be sent on a reconnect (it would only be
/// refused). The shape alone is not enough — a community password can be 32
/// hex characters too — so this waits for the member list to say Owner.
fn forget_spent_claim_token(conn: &mut PartyServerConn) {
    if conn.password_proven {
        return;
    }
    let Some(me) = conn.member_id else { return };
    let Some(mine) = conn.members.iter().find(|m| m.id == me) else {
        return;
    };
    let owner = mine.role == Role::Owner;
    // Decided once per connection: the first member list that names us
    // settles what the password was.
    conn.password_proven = true;
    if owner
        && conn
            .rejoin_password
            .as_deref()
            .is_some_and(looks_like_claim_token)
    {
        // The server lets its owner back in on their key alone; one too old
        // for that refuses, and the shell asks for the password then.
        conn.rejoin_password = None;
    }
}

/// Reconnect delays: quick at first (a server restart takes seconds), then
/// once a minute, and never give up while the app is open.
fn reconnect_delay(attempts: u32) -> std::time::Duration {
    const STEPS: [u64; 6] = [2, 4, 8, 15, 30, 60];
    std::time::Duration::from_secs(STEPS[(attempts as usize).min(STEPS.len() - 1)])
}

/// A dropped community connection that is due for another try.
#[derive(Debug, Clone)]
pub struct ReconnectPlan {
    pub server_id: Uuid,
    pub address: String,
    /// The pinned fingerprint: a reconnect never trusts a new key.
    pub fingerprint: String,
}

impl PartyServerConn {
    fn new(
        address: &str,
        username: &str,
        fingerprint: String,
        outgoing_tx: mpsc::UnboundedSender<PartyRequest>,
        incoming_rx: mpsc::UnboundedReceiver<Incoming>,
        pumps: Option<Pumps>,
    ) -> Self {
        Self {
            address: address.to_string(),
            username: username.to_string(),
            server_name: String::new(),
            server_fingerprint: fingerprint,
            member_id: None,
            status: PartyStatus::Connecting,
            channels: Vec::new(),
            members: Vec::new(),
            messages: HashMap::new(),
            last_error: None,
            last_notice: None,
            files: Vec::new(),
            quota: None,
            audit: Vec::new(),
            banned: None,
            deletions_seen: 0,
            history_requested: HashSet::new(),
            history_asks: VecDeque::new(),
            history_exhausted: HashSet::new(),
            awaiting: VecDeque::new(),
            in_doubt: Vec::new(),
            pulse: Pulse::new(pumps),
            outgoing_tx,
            incoming_rx,
            pending_downloads: HashMap::new(),
            chunked_downloads: HashMap::new(),
            rejoin_password: None,
            rejoin_known: false,
            password_proven: false,
            was_joined: false,
            reconnect: ReconnectState::default(),
        }
    }

    /// The password a later launch may rejoin with: the one this connection
    /// joined with, while it is still good. `None` after a refusal, for a spent
    /// owner claim token, and for an open community.
    pub fn password_to_remember(&self) -> Option<&str> {
        if self.rejoin_known {
            self.rejoin_password.as_deref()
        } else {
            None
        }
    }

    /// See `password_proven`: whether the password this connection joined
    /// with is the remembered one.
    pub fn joined_with_remembered_password(&self) -> bool {
        self.password_proven
    }

    /// Dropped, and a rejoin is scheduled or running.
    pub fn reconnect_pending(&self) -> bool {
        self.status == PartyStatus::Disconnected
            && (self.reconnect.in_flight || self.reconnect.next_at.is_some())
    }

    /// The connection dropped: if it had been joined, schedule a rejoin.
    fn mark_disconnected(&mut self) {
        // A refused join stays refused: retrying a wrong password is a guessing
        // loop, and the server counts those.
        if matches!(self.status, PartyStatus::Rejected(_)) {
            return;
        }
        let was_live = self.status != PartyStatus::Disconnected;
        self.status = PartyStatus::Disconnected;
        fail_pending_downloads(self, "connection closed");
        if was_live
            && self.was_joined
            && self.rejoin_known
            && self.reconnect.next_at.is_none()
            && !self.reconnect.in_flight
        {
            self.reconnect.next_at =
                Some(std::time::Instant::now() + reconnect_delay(self.reconnect.attempts));
        }
    }

    fn send(&self, req: PartyRequest) -> Result<()> {
        self.outgoing_tx
            .send(req)
            .map_err(|_| anyhow!("connection to server is closed"))
    }

    /// Notice a connection that died without a word (Wi-Fi gone, laptop
    /// asleep, server unplugged) and schedule its rejoin.
    fn check_pulse(&mut self, now: std::time::Instant) {
        if !matches!(self.status, PartyStatus::Joined | PartyStatus::Connecting) {
            return;
        }
        let written = self.pulse.written.load(Ordering::Relaxed);
        if written != self.pulse.written_seen {
            self.pulse.written_seen = written;
            // The probe itself getting out proves nothing about the server:
            // it only gives it that long to answer.
            self.pulse.last_sign = now;
            if self.pulse.probed.is_some() {
                self.pulse.probed = Some(now);
            }
        }
        match self.pulse.probed {
            None if now.duration_since(self.pulse.last_sign) >= PROBE_AFTER_SILENCE => {
                let _ = self.send(PartyRequest::ListChannels);
                self.pulse.probed = Some(now);
            }
            Some(at) => {
                let downloading =
                    !self.pending_downloads.is_empty() || !self.chunked_downloads.is_empty();
                let limit = if downloading {
                    PROBE_TIMEOUT_DOWNLOADING
                } else {
                    PROBE_TIMEOUT
                };
                if now.duration_since(at) >= limit {
                    tracing::info!(address = %self.address, "the community server stopped answering");
                    if let Some(pumps) = self.pulse.pumps.take() {
                        pumps.abort();
                    }
                    // Nothing sent from here on may look delivered.
                    self.outgoing_tx = mpsc::unbounded_channel().0;
                    self.mark_disconnected();
                }
            }
            None => {}
        }
    }

    /// Take over what `old` had sent and got no answer for. Texts stay on
    /// screen, unconfirmed, until the history says whether they were stored.
    /// The bytes of a file are not kept, so a file is reported instead.
    fn inherit_unanswered(&mut self, old: &mut PartyServerConn) {
        let mut in_doubt = std::mem::take(&mut old.in_doubt);
        let mut lost_file = false;
        for reply in old.awaiting.drain(..) {
            match reply {
                AwaitingReply::Send {
                    thread,
                    shown: Some(shown),
                } if matches!(shown.payload, MessagePayload::Text(_)) => {
                    let known = self
                        .messages
                        .get(&thread)
                        .into_iter()
                        .flatten()
                        .map(|e| e.seq)
                        .filter(|s| *s != 0)
                        .collect();
                    in_doubt.push(InDoubt {
                        thread,
                        shown,
                        known,
                    });
                }
                AwaitingReply::Send {
                    thread,
                    shown: Some(shown),
                }
                | AwaitingReply::UploadOffer { thread, shown, .. } => {
                    self.take_back(thread, &shown);
                    lost_file = true;
                }
                AwaitingReply::Send { shown: None, .. } => lost_file = true,
            }
        }
        if lost_file {
            self.last_error = Some(FILE_IN_DOUBT.to_string());
        }
        self.in_doubt = in_doubt;
    }

    /// What the threads hold now is in: each text in doubt either has its stored
    /// copy (the unconfirmed one goes) or never got there, and is sent again.
    fn settle_in_doubt(&mut self) {
        if self.in_doubt.is_empty()
            || self
                .history_asks
                .iter()
                .any(|a| !matches!(a.want, HistoryWant::Before { .. }))
            || self.history_requested.is_empty()
        {
            return;
        }
        let Some(me) = self.member_id else { return };
        let mut taken: HashSet<(Uuid, u64)> = HashSet::new();
        for InDoubt {
            thread,
            shown,
            known,
        } in std::mem::take(&mut self.in_doubt)
        {
            let find = |wanted: &dyn Fn(&Envelope) -> bool| {
                self.messages
                    .get(&thread)
                    .into_iter()
                    .flatten()
                    .find(|e| {
                        e.seq != 0
                            && e.sender == me
                            && wanted(e)
                            && !known.contains(&e.seq)
                            && !taken.contains(&(thread, e.seq))
                    })
                    .map(|e| e.seq)
            };
            // Stored, then deleted by a moderator: sending it again would undo that.
            let stored =
                find(&|e| e.payload == shown.payload).or_else(|| find(&Envelope::is_deleted));
            if let Some(seq) = stored {
                taken.insert((thread, seq));
                self.take_back(thread, &shown);
                continue;
            }
            let MessagePayload::Text(text) = shown.payload.clone() else {
                continue;
            };
            let request = if self.channels.iter().any(|c| c.id == thread) {
                Some(PartyRequest::PostMessage {
                    channel: thread,
                    text,
                })
            } else {
                self.members
                    .iter()
                    .find(|m| dm_thread_id(me, m.id) == thread)
                    .map(|m| PartyRequest::SendDm { to: m.id, text })
            };
            let Some(request) = request else {
                self.take_back(thread, &shown);
                self.last_error = Some("Not sent: unknown channel".to_string());
                continue;
            };
            self.awaiting.push_back(AwaitingReply::Send {
                thread,
                shown: Some(shown),
            });
            if self.send(request).is_err() {
                // Dropped again already: still in `awaiting`, so the next
                // reconnect takes it over.
                return;
            }
        }
    }

    fn me(&self) -> Result<Uuid> {
        self.member_id.ok_or_else(|| anyhow!("not joined yet"))
    }

    /// Show an outgoing message and send the request that stores it.
    fn send_shown(&mut self, thread: Uuid, shown: Envelope, req: PartyRequest) -> Result<()> {
        self.show(thread, shown.clone());
        self.awaiting.push_back(AwaitingReply::Send {
            thread,
            shown: Some(shown.clone()),
        });
        self.send_or_take_back(req, thread, &shown)
    }

    /// Offer a chunked upload, holding its bytes until the server accepts (so a
    /// refused file costs one round trip, not a full transfer).
    fn offer_upload(
        &mut self,
        thread: Uuid,
        shown: Envelope,
        req: PartyRequest,
        data: Vec<u8>,
    ) -> Result<()> {
        self.show(thread, shown.clone());
        self.awaiting.push_back(AwaitingReply::UploadOffer {
            thread,
            shown: shown.clone(),
            data,
        });
        self.send_or_take_back(req, thread, &shown)
    }

    fn show(&mut self, thread: Uuid, shown: Envelope) {
        debug_assert_eq!(shown.seq, 0, "an unconfirmed send carries seq 0");
        self.messages.entry(thread).or_default().push(shown);
    }

    /// If the connection is gone nothing will answer: take the message back so
    /// the caller's error is the only outcome.
    fn send_or_take_back(
        &mut self,
        req: PartyRequest,
        thread: Uuid,
        shown: &Envelope,
    ) -> Result<()> {
        let sent = self.send(req);
        if sent.is_err() {
            self.awaiting.pop_back();
            self.take_back(thread, shown);
        }
        sent
    }

    fn find_unconfirmed(&self, thread: Uuid, shown: &Envelope) -> Option<usize> {
        self.messages
            .get(&thread)?
            .iter()
            .position(|e| e.seq == 0 && e == shown)
    }

    /// Remove an unconfirmed message. Returns whether it was still there.
    fn take_back(&mut self, thread: Uuid, shown: &Envelope) -> bool {
        let Some(index) = self.find_unconfirmed(thread, shown) else {
            return false;
        };
        self.messages
            .get_mut(&thread)
            .expect("found above")
            .remove(index);
        true
    }

    /// The server stored the oldest awaited send as `seq`: stamp it on screen.
    fn confirm_oldest(&mut self, seq: u64) {
        let Some(AwaitingReply::Send { thread, shown }) = self.awaiting.pop_front() else {
            tracing::warn!(seq, "MessagePosted with no send awaiting it");
            return;
        };
        let Some(shown) = shown else { return };
        let Some(index) = self.find_unconfirmed(thread, &shown) else {
            return;
        };
        let list = self.messages.get_mut(&thread).expect("found above");
        if list.iter().any(|e| e.seq == seq) {
            // A history page already delivered the stored copy.
            list.remove(index);
        } else {
            list[index].seq = seq;
        }
    }

    /// The server refused the oldest awaited send or offer: take its message
    /// back (and drop an offer's bytes). Returns whether one was retracted.
    fn retract_oldest(&mut self) -> bool {
        match self.awaiting.pop_front() {
            Some(AwaitingReply::Send {
                thread,
                shown: Some(shown),
            })
            | Some(AwaitingReply::UploadOffer { thread, shown, .. }) => {
                self.take_back(thread, &shown)
            }
            Some(AwaitingReply::Send { shown: None, .. }) | None => false,
        }
    }

    /// The server accepted the oldest offer as `upload`: stream and finish it.
    fn stream_accepted_upload(&mut self, upload: Uuid, chunk_size: u32) {
        let Some(AwaitingReply::UploadOffer {
            thread,
            shown,
            data,
        }) = self.awaiting.pop_front()
        else {
            tracing::warn!(%upload, "UploadReady with no upload offer awaiting it");
            let _ = self.send(PartyRequest::CancelUpload { upload });
            return;
        };
        // Bounded: a 0/1-byte chunk size would queue millions of requests.
        let chunk = (chunk_size as usize).clamp(MIN_UPLOAD_CHUNK_BYTES, PARTY_CHUNK_BYTES);
        for part in data.chunks(chunk) {
            let req = PartyRequest::UploadChunk {
                upload,
                data: part.to_vec(),
            };
            if self.send(req).is_err() {
                return;
            }
        }
        // `FinishUpload` is answered like a send; queued now, after anything
        // sent since the offer.
        self.awaiting.push_back(AwaitingReply::Send {
            thread,
            shown: Some(shown),
        });
        let _ = self.send(PartyRequest::FinishUpload { upload });
    }

    /// Ask for the end of a thread's durable history once per connection.
    fn request_history_once(&mut self, thread: Uuid, dm_peer: Option<Uuid>) {
        if self.history_requested.insert(thread) {
            match self.in_doubt_since(thread) {
                Some(since) => self.ask_history(thread, dm_peer, since, HistoryWant::Onward),
                None => self.ask_history(thread, dm_peer, NEWEST_PAGE, HistoryWant::Newest),
            }
        }
    }

    /// The last message held when a text still in doubt was sent. Everything
    /// after it has to be read: in a busy channel the stored copy may be older
    /// than the newest page, and would be taken for lost and sent twice.
    fn in_doubt_since(&self, thread: Uuid) -> Option<u64> {
        self.in_doubt
            .iter()
            .filter(|d| d.thread == thread)
            .map(|d| d.known.iter().copied().max().unwrap_or(0))
            .min()
    }

    fn ask_history(
        &mut self,
        thread: Uuid,
        dm_peer: Option<Uuid>,
        since_seq: u64,
        want: HistoryWant,
    ) {
        if self
            .send(history_request(thread, dm_peer, since_seq))
            .is_ok()
        {
            self.history_asks.push_back(HistoryAsk {
                thread,
                dm_peer,
                since: since_seq,
                want,
            });
        }
    }

    /// Ask for the page before the oldest message loaded, unless there is none
    /// or it is already on its way.
    fn request_earlier(&mut self, thread: Uuid, dm_peer: Option<Uuid>) {
        let waiting = self
            .history_asks
            .iter()
            .any(|a| a.thread == thread && matches!(a.want, HistoryWant::Before { .. }));
        if waiting || self.earlier_messages(thread) == 0 {
            return;
        }
        let Some(before) = self.oldest_loaded(thread) else {
            return;
        };
        let since = before.saturating_sub(1 + MAX_HISTORY_BATCH as u64);
        let got = Vec::new();
        self.ask_history(thread, dm_peer, since, HistoryWant::Before { before, got });
    }

    fn oldest_loaded(&self, thread: Uuid) -> Option<u64> {
        let messages = self.messages.get(&thread)?;
        messages.iter().map(|e| e.seq).filter(|&s| s != 0).min()
    }

    /// How many messages of a thread are on the server but not loaded here.
    pub fn earlier_messages(&self, thread: Uuid) -> usize {
        if self.history_exhausted.contains(&thread) {
            return 0;
        }
        self.oldest_loaded(thread).map_or(0, |oldest| {
            usize::try_from(oldest - 1).unwrap_or(usize::MAX)
        })
    }

    /// How many messages a thread has, loaded or not (its highest sequence
    /// number), plus our own still on their way. Read marks count against it.
    pub fn thread_total(&self, thread: Uuid) -> usize {
        let Some(messages) = self.messages.get(&thread) else {
            return 0;
        };
        let pending = messages.iter().filter(|e| e.seq == 0).count();
        let newest = messages.iter().map(|e| e.seq).max().unwrap_or(0);
        usize::try_from(newest)
            .unwrap_or(usize::MAX)
            .saturating_add(pending)
    }

    /// An old message sent again was deleted since: blank it wherever it is
    /// held. One not loaded here must not be added, or it would land at the end
    /// of the thread; its page brings it, blanked. `false` for a seq past the
    /// newest loaded, which is an ordinary arrival.
    fn apply_deletion(&mut self, env: &Envelope) -> bool {
        // A page still being completed holds messages not on screen yet.
        for ask in &mut self.history_asks {
            if let HistoryWant::Before { got, .. } = &mut ask.want {
                if ask.thread == env.channel {
                    if let Some(held) = got.iter_mut().find(|e| e.seq == env.seq) {
                        held.payload = env.payload.clone();
                    }
                }
            }
        }
        let Some(thread) = self.messages.get_mut(&env.channel) else {
            return false;
        };
        if let Some(known) = thread.iter_mut().find(|e| e.seq == env.seq) {
            known.payload = env.payload.clone();
            self.deletions_seen += 1;
            return true;
        }
        thread.iter().any(|e| e.seq > env.seq)
    }

    /// Add a page to a thread by seq, keeping unconfirmed sends at the end.
    /// Seq 0 is ours alone (see `Message`), so an envelope carrying it is
    /// dropped. One known-seq set per page keeps it linear (PERF-05), and the
    /// sort runs only when something was added.
    fn merge_history(&mut self, thread: Uuid, page: Vec<Envelope>) {
        let existing = self.messages.entry(thread).or_default();
        // Deleted while we were away: the copy held here still has the text.
        let deleted: HashMap<u64, &Envelope> = page
            .iter()
            .filter(|e| e.seq != 0 && e.is_deleted())
            .map(|e| (e.seq, e))
            .collect();
        if !deleted.is_empty() {
            for held in existing.iter_mut().filter(|e| !e.is_deleted()) {
                if let Some(env) = deleted.get(&held.seq) {
                    held.payload = env.payload.clone();
                    self.deletions_seen += 1;
                }
            }
        }
        let mut known: HashSet<u64> = existing.iter().map(|e| e.seq).filter(|&s| s != 0).collect();
        let before = existing.len();
        existing.extend(
            page.into_iter()
                .filter(|e| e.seq != 0 && known.insert(e.seq)),
        );
        if existing.len() != before {
            existing.sort_by_key(|e| if e.seq == 0 { u64::MAX } else { e.seq });
        }
    }

    /// Match a `History` page to the request it answers. Requests are answered
    /// in order, so one passed over will never be.
    fn take_history_ask(&mut self, page_thread: Option<Uuid>) -> Option<HistoryAsk> {
        let index = match page_thread {
            None => 0,
            Some(thread) => self.history_asks.iter().position(|a| a.thread == thread)?,
        };
        self.history_asks.drain(..index);
        self.history_asks.pop_front()
    }

    fn apply_history(&mut self, page: Vec<Envelope>) {
        let page_thread = page.first().map(|e| e.channel);
        let page: Vec<Envelope> = page
            .into_iter()
            .filter(|e| Some(e.channel) == page_thread)
            .collect();
        let page_end = page.iter().map(|e| e.seq).max().filter(|&s| s != 0);
        // A page is cut short by count *or* size.
        let cut_short = history_page_may_continue(&page);
        let ask = match (self.take_history_ask(page_thread), page_thread) {
            (Some(ask), _) => ask,
            (None, Some(thread)) => HistoryAsk {
                thread,
                dm_peer: self.dm_peer_of(thread),
                since: 0,
                want: HistoryWant::Onward,
            },
            (None, None) => return,
        };
        let HistoryAsk {
            thread,
            dm_peer,
            since: asked_since,
            want,
        } = ask;
        // Going on after a page that brought nothing new would let a server
        // that repeats itself keep us asking for ever.
        let next = page_end.filter(|&end| end > asked_since);
        match want {
            HistoryWant::Newest if page_end.is_none() => {
                // Empty, or a server that cannot answer this: page up from what
                // we hold.
                let since = self
                    .messages
                    .get(&thread)
                    .and_then(|m| m.iter().map(|e| e.seq).max())
                    .unwrap_or(0);
                self.ask_history(thread, dm_peer, since, HistoryWant::Onward);
            }
            HistoryWant::Newest => {
                let start = page.iter().map(|e| e.seq).filter(|&s| s != 0).min();
                self.drop_before_gap(thread, start.unwrap_or(1));
                self.merge_history(thread, page);
            }
            HistoryWant::Onward => {
                self.merge_history(thread, page);
                // From where *this page* ends — not the newest seq in the
                // thread, which a live broadcast may have pushed far ahead:
                // asking after that skipped everything in between (APP-08).
                if let (true, Some(since)) = (cut_short, next) {
                    self.ask_history(thread, dm_peer, since, HistoryWant::Onward);
                }
            }
            HistoryWant::Before { before, mut got } => {
                let wanted = |e: &Envelope| e.seq > asked_since && e.seq < before;
                got.extend(page.into_iter().filter(wanted));
                match next {
                    Some(end) if end.saturating_add(1) < before => {
                        let want = HistoryWant::Before { before, got };
                        self.ask_history(thread, dm_peer, end, want);
                    }
                    _ => {
                        // Retention deletes from the start of a thread, so its
                        // first message need not be number 1.
                        if got.iter().all(|e| e.seq == 0) {
                            self.history_exhausted.insert(thread);
                        }
                        self.merge_history(thread, got);
                    }
                }
            }
        }
    }

    /// After a reconnect the newest page may start well past what was loaded
    /// before the drop. Keep the thread continuous: what is before the gap goes,
    /// and comes back with the rest when the reader asks for earlier messages.
    fn drop_before_gap(&mut self, thread: Uuid, page_start: u64) {
        let Some(messages) = self.messages.get_mut(&thread) else {
            return;
        };
        let held = messages.iter().map(|e| e.seq).filter(|&s| s < page_start);
        if held
            .max()
            .is_some_and(|last| last != 0 && last + 1 < page_start)
        {
            messages.retain(|e| e.seq == 0 || e.seq >= page_start);
            self.history_exhausted.remove(&thread);
        }
    }

    fn dm_peer_of(&self, thread: Uuid) -> Option<Uuid> {
        let me = self.member_id?;
        self.members
            .iter()
            .map(|m| m.id)
            .find(|id| dm_thread_id(me, *id) == thread)
    }
}

fn history_request(thread: Uuid, dm_peer: Option<Uuid>, since_seq: u64) -> PartyRequest {
    match dm_peer {
        Some(with) => PartyRequest::FetchDmHistory { with, since_seq },
        None => PartyRequest::FetchHistory {
            channel: thread,
            since_seq,
        },
    }
}

/// Owns the client's Party-server connections.
#[derive(Default)]
pub struct PartyManager {
    servers: HashMap<Uuid, PartyServerConn>,
    /// Last connection error, shown until dismissed or superseded.
    last_error: Option<String>,
}

impl PartyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_last_error(&mut self, message: String) {
        self.last_error = Some(message);
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_last_error(&mut self) {
        self.last_error = None;
    }

    /// Connect, handshake and (once verified) join, queueing the directory
    /// fetch. `expected_fingerprint` is checked **before** the `Join` frame —
    /// which carries the username and password — is written. With `None` (first
    /// contact) it hangs up after the handshake and returns
    /// [`PartyJoinOutcome::NeedsVerification`]; the shell calls again with the
    /// fingerprint the user accepted. There is deliberately no "trust whatever
    /// answers" mode (audit SRV-05 / TAURI-01 / TUI-02 / UI-01).
    pub async fn connect_and_join(
        &mut self,
        address: &str,
        username: &str,
        password: Option<String>,
        privkey: &RsaPrivateKey,
        expected_fingerprint: Option<&str>,
    ) -> Result<PartyJoinOutcome> {
        self.last_error = None;
        match Self::dial(address, privkey, expected_fingerprint).await? {
            PartyDial::NeedsVerification { fingerprint, sas } => {
                Ok(PartyJoinOutcome::NeedsVerification { fingerprint, sas })
            }
            PartyDial::Verified(verified) => self.attach(address, username, password, *verified),
        }
    }

    /// The network half of [`connect_and_join`](Self::connect_and_join): reach
    /// the server, handshake, check the fingerprint. Touches no manager state
    /// (so a shell can run it without holding its lock) and sends nothing.
    pub async fn dial(
        address: &str,
        privkey: &RsaPrivateKey,
        expected_fingerprint: Option<&str>,
    ) -> Result<PartyDial> {
        use messenger_core::party::PartyClient;

        let (host, port) = parse_host_port(address, Some(messenger_core::PARTY_PORT_DEFAULT))?;
        // An address with no port meant 12345 before 1.18 (the community
        // default moved to 12346 then), and saved communities keep the
        // address as typed: a server still on the old default must not stop
        // being reachable on upgrade. Only a *refused* connection falls back,
        // and the key is checked against the pin either way.
        let legacy_port = parse_host_port(address, None)
            .is_err()
            .then_some(messenger_core::PORT_DEFAULT)
            .filter(|legacy| *legacy != port);
        // Bounded: callers hold their UI loop or the party lock (TUI-08, APP-10).
        let client = tokio::time::timeout(PARTY_CONNECT_TIMEOUT, async {
            let stream = match tokio::net::TcpStream::connect((host.as_str(), port)).await {
                Ok(stream) => stream,
                Err(e) => match legacy_port {
                    Some(legacy) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                        tracing::info!(%address, legacy, "community refused on the default port; trying the pre-1.18 one");
                        tokio::net::TcpStream::connect((host.as_str(), legacy)).await?
                    }
                    _ => return Err(e.into()),
                },
            };
            // Frames are small and latency-bound: no Nagle (audit NET-04).
            stream.set_nodelay(true).ok();
            PartyClient::connect(stream, privkey, Uuid::new_v4()).await
        })
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "Could not reach {address} within {} seconds",
                PARTY_CONNECT_TIMEOUT.as_secs()
            )
        })??;
        let fingerprint = client.server_fingerprint().to_string();
        match expected_fingerprint
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            // Returning drops `client`, closing the stream with nothing sent.
            Some(expected) if !expected.eq_ignore_ascii_case(&fingerprint) => {
                bail!(
                    "SECURITY: this server's identity is not the one you verified \
                     (expected {}…, got {}…). Your username and password were NOT sent. \
                     If the operator redeployed the server this may be expected — leave \
                     the saved community and rejoin to verify the new identity. \
                     Otherwise, do not proceed.",
                    &expected[..16.min(expected.len())],
                    &fingerprint[..16.min(fingerprint.len())]
                );
            }
            Some(_) => Ok(PartyDial::Verified(Box::new(VerifiedParty {
                client,
                fingerprint,
            }))),
            None => {
                let sas = client.sas().to_string();
                Ok(PartyDial::NeedsVerification { fingerprint, sas })
            }
        }
    }

    /// The state half of [`connect_and_join`](Self::connect_and_join): send the
    /// `Join` (the credentials) on a verified connection and register it.
    pub fn attach(
        &mut self,
        address: &str,
        username: &str,
        password: Option<String>,
        verified: VerifiedParty,
    ) -> Result<PartyJoinOutcome> {
        self.last_error = None;
        let VerifiedParty {
            client,
            fingerprint,
        } = verified;
        let (outgoing_tx, incoming_rx, pumps) = spawn_pumps(client);

        let mut conn = PartyServerConn::new(
            address,
            username,
            fingerprint.clone(),
            outgoing_tx,
            incoming_rx,
            Some(pumps),
        );
        conn.rejoin_password = password.clone();
        conn.rejoin_known = true;
        conn.send(PartyRequest::Join {
            username: username.to_string(),
            password,
        })?;
        conn.send(PartyRequest::ListChannels)?;
        conn.send(PartyRequest::ListMembers)?;

        let server_id = Uuid::new_v4();
        self.servers.insert(server_id, conn);
        Ok(PartyJoinOutcome::Joining {
            server_id,
            fingerprint,
        })
    }

    /// The password `server_id` joined with came from the saved list, where
    /// only a password that already got us in is ever written — never the
    /// one-time claim token, which is forgotten as soon as it is spent.
    /// Must be called before the server answers (under the same lock as
    /// `attach`), so a refusal is attributed to the saved password.
    pub fn mark_password_proven(&mut self, server_id: Uuid) {
        if let Some(conn) = self.servers.get_mut(&server_id) {
            conn.password_proven = true;
        }
    }

    /// A community from the saved list, before any connection to it: shown
    /// as reconnecting, and dialled by the ordinary reconnect machinery
    /// ([`Self::due_reconnects`] → [`Self::reattach`]) against its pin, with
    /// its remembered password. Being in the manager from the start is what
    /// lets the user see it while it is unreachable, leave it, and read a
    /// changed server key (`reconnect_failed` keeps a `SECURITY` error on it
    /// and stops) — a launch rejoin run beside the manager did none of that.
    pub fn add_saved(
        &mut self,
        address: &str,
        username: &str,
        name: &str,
        fingerprint: &str,
        password: Option<String>,
    ) -> Uuid {
        // No connection yet: both channel ends are closed.
        let (outgoing_tx, _) = mpsc::unbounded_channel();
        let (_, incoming_rx) = mpsc::unbounded_channel();
        let mut conn = PartyServerConn::new(
            address,
            username,
            fingerprint.to_string(),
            outgoing_tx,
            incoming_rx,
            None,
        );
        conn.server_name = name.to_string();
        conn.status = PartyStatus::Disconnected;
        conn.rejoin_password = password;
        conn.rejoin_known = true;
        conn.password_proven = true;
        conn.was_joined = true;
        conn.reconnect.next_at = Some(std::time::Instant::now());
        let server_id = Uuid::new_v4();
        self.servers.insert(server_id, conn);
        server_id
    }

    /// Dropped connections whose next reconnect attempt is due, marked as in
    /// flight. The shell dials each (with no lock held — see [`Self::dial`])
    /// against the pinned fingerprint, then calls [`Self::reattach`] or
    /// [`Self::reconnect_failed`].
    pub fn due_reconnects(&mut self, now: std::time::Instant) -> Vec<ReconnectPlan> {
        let mut plans = Vec::new();
        for (id, conn) in self.servers.iter_mut() {
            let due = conn.status == PartyStatus::Disconnected
                && !conn.reconnect.in_flight
                && conn.reconnect.next_at.is_some_and(|t| t <= now)
                && !conn.server_fingerprint.is_empty();
            if due {
                conn.reconnect.in_flight = true;
                conn.reconnect.next_at = None;
                plans.push(ReconnectPlan {
                    server_id: *id,
                    address: conn.address.clone(),
                    fingerprint: conn.server_fingerprint.clone(),
                });
            }
        }
        plans
    }

    /// Cut a live connection from this side, as a network drop or a server
    /// restart would: the pumps end and the manager sees `Disconnected`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn drop_connection_for_test(&mut self, server_id: Uuid) {
        if let Some(conn) = self.servers.get_mut(&server_id) {
            conn.outgoing_tx = mpsc::unbounded_channel().0;
        }
    }

    /// Ask for an immediate reconnect of a dropped community (the Rejoin button
    /// when the password is still known). Returns false when there is nothing
    /// to retry with, and the shell should ask for the password instead.
    pub fn reconnect_now(&mut self, server_id: Uuid) -> bool {
        let Some(conn) = self.servers.get_mut(&server_id) else {
            return false;
        };
        if conn.status != PartyStatus::Disconnected || !conn.was_joined || !conn.rejoin_known {
            return false;
        }
        if !conn.reconnect.in_flight {
            conn.reconnect.next_at = Some(std::time::Instant::now());
        }
        true
    }

    /// A reconnect attempt failed: back off and try again later.
    pub fn reconnect_failed(&mut self, server_id: Uuid, error: &str) {
        if let Some(conn) = self.servers.get_mut(&server_id) {
            conn.reconnect.in_flight = false;
            conn.reconnect.attempts = conn.reconnect.attempts.saturating_add(1);
            // A changed key is not a network blip: stop and say so.
            if error.starts_with("SECURITY") {
                conn.last_error = Some(error.to_string());
                conn.reconnect.next_at = None;
                return;
            }
            conn.reconnect.next_at =
                Some(std::time::Instant::now() + reconnect_delay(conn.reconnect.attempts));
        }
    }

    /// Rejoin a dropped community on a freshly verified connection, keeping its
    /// id (the UI's selection) and the history already on screen.
    pub fn reattach(&mut self, server_id: Uuid, verified: VerifiedParty) -> Result<()> {
        let Some(mut old) = self.servers.remove(&server_id) else {
            bail!("unknown community");
        };
        if verified.fingerprint != old.server_fingerprint {
            let fp = old.server_fingerprint.clone();
            self.servers.insert(server_id, old);
            bail!(
                "SECURITY: the server's key changed (expected {}…)",
                &fp[..16.min(fp.len())]
            );
        }
        let (outgoing_tx, incoming_rx, pumps) = spawn_pumps(verified.client);
        let mut conn = PartyServerConn::new(
            &old.address,
            &old.username,
            old.server_fingerprint.clone(),
            outgoing_tx,
            incoming_rx,
            Some(pumps),
        );
        conn.server_name = std::mem::take(&mut old.server_name);
        conn.messages = std::mem::take(&mut old.messages);
        conn.inherit_unanswered(&mut old);
        conn.rejoin_password = old.rejoin_password.clone();
        conn.rejoin_known = old.rejoin_known;
        // Who we were on this server. A fresh connection learns its member
        // id only at `Joined`, and both auto-reconnect and Rejoin used to
        // require one: a drop between this handshake and `Joined` (a
        // restart, a flap, the pre-join deadline) ended reconnecting for
        // good, and Rejoin asked for a password it still had.
        conn.member_id = old.member_id;
        conn.was_joined = old.was_joined;
        conn.reconnect.attempts = old.reconnect.attempts;
        // It got us in on the connection that dropped.
        conn.password_proven = old.rejoin_password.is_some();
        // In the manager *before* anything is sent: a send failing on pumps
        // that already died used to drop the community, and its remembered
        // password, from the manager altogether.
        let join = PartyRequest::Join {
            username: old.username,
            password: old.rejoin_password,
        };
        self.servers.insert(server_id, conn);
        let conn = self
            .servers
            .get_mut(&server_id)
            .expect("inserted just above");
        let sent = conn
            .send(join)
            .and_then(|()| conn.send(PartyRequest::ListChannels))
            .and_then(|()| conn.send(PartyRequest::ListMembers));
        if sent.is_err() {
            conn.status = PartyStatus::Disconnected;
        }
        sent
    }
}

/// Start the two pumps of a verified connection: one per direction, because
/// `recv_framed` is not cancel-safe, so a read must never lose a `select!`
/// race mid-frame.
fn spawn_pumps(
    client: messenger_core::party::PartyClient<tokio::net::TcpStream>,
) -> (
    mpsc::UnboundedSender<PartyRequest>,
    mpsc::UnboundedReceiver<Incoming>,
    Pumps,
) {
    let (mut reader, mut writer) = client.split();

    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<PartyRequest>();
    let (incoming_tx, incoming_rx) = mpsc::unbounded_channel::<Incoming>();

    // Two independent pumps, one per direction: `recv_framed` is not
    // cancel-safe, so a read must never lose a `select!` race mid-frame.
    let written = Arc::new(AtomicU64::new(0));
    let count = written.clone();
    let task = tokio::spawn(async move {
        let send_requests = async {
            while let Some(req) = outgoing_rx.recv().await {
                if writer.send(&req).await.is_err() {
                    break;
                }
                count.fetch_add(1, Ordering::Relaxed);
            }
        };
        let forward_responses = async {
            while let Ok(resp) = reader.recv().await {
                if incoming_tx.send(Incoming::Response(resp)).is_err() {
                    break;
                }
            }
        };
        // Either ending ends the connection; nothing reads after it.
        tokio::select! {
            _ = send_requests => {}
            _ = forward_responses => {}
        }
        let _ = incoming_tx.send(Incoming::Disconnected);
    });
    let pumps = Pumps {
        task: task.abort_handle(),
        written,
    };
    (outgoing_tx, incoming_rx, pumps)
}

impl PartyManager {
    /// Post a message to a channel (shown locally right away).
    pub fn post(&mut self, server_id: Uuid, channel: Uuid, text: String) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let shown = outgoing(conn.me()?, channel, MessagePayload::Text(text.clone()));
        conn.send_shown(channel, shown, PartyRequest::PostMessage { channel, text })
    }

    /// Send a direct message (shown locally under the shared DM thread id).
    pub fn send_dm(&mut self, server_id: Uuid, to: Uuid, text: String) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let me = conn.me()?;
        let thread = dm_thread_id(me, to);
        let shown = outgoing(me, thread, MessagePayload::Text(text.clone()));
        conn.send_shown(thread, shown, PartyRequest::SendDm { to, text })
    }

    /// Request DM history with another member (once per connection).
    pub fn fetch_dm_history(&mut self, server_id: Uuid, with: Uuid) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let thread = dm_thread_id(conn.me()?, with);
        conn.request_history_once(thread, Some(with));
        Ok(())
    }

    /// Messages in the DM thread with `peer` on a given server (empty if none).
    pub fn dm_messages(&self, server_id: Uuid, peer: Uuid) -> Vec<Envelope> {
        self.servers
            .get(&server_id)
            .and_then(|conn| conn.messages.get(&dm_thread_id(conn.member_id?, peer)))
            .cloned()
            .unwrap_or_default()
    }

    /// Create a channel; the refreshed list arrives on a later poll.
    pub fn create_channel(&self, server_id: Uuid, name: String) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::CreateChannel { name })
    }

    /// Create a channel of a specific kind (`members` seeds a private channel).
    pub fn create_channel_of_kind(
        &self,
        server_id: Uuid,
        name: String,
        kind: ChannelKind,
        members: Vec<Uuid>,
    ) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::CreateChannelOfKind {
                name,
                kind,
                members,
            })
    }

    /// Delete a channel and its history (admins only, enforced by the server).
    pub fn delete_channel(&self, server_id: Uuid, channel: Uuid) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::DeleteChannel { channel })
    }

    /// Change a channel's kind and private membership (admins only).
    pub fn set_channel_access(
        &self,
        server_id: Uuid,
        channel: Uuid,
        kind: ChannelKind,
        members: Vec<Uuid>,
    ) -> Result<()> {
        self.conn(server_id)?.send(PartyRequest::SetChannelAccess {
            channel,
            kind,
            members,
        })
    }

    /// Change another member's role (admins only).
    pub fn set_role(&self, server_id: Uuid, member: Uuid, role: Role) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::SetRole { member, role })
    }

    /// Remove a member, and with `ban` refuse their identity from now on
    /// (admins only).
    pub fn remove_member(&self, server_id: Uuid, member: Uuid, ban: bool) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::RemoveMember { member, ban })
    }

    /// Lift a ban (admins only), and refresh `PartyServerConn::banned`.
    pub fn unban(&mut self, server_id: Uuid, member: Uuid) -> Result<()> {
        self.conn(server_id)?.send(PartyRequest::Unban { member })?;
        self.refresh_banned(server_id)
    }

    /// Refresh `PartyServerConn::banned`. Only when the user asks: a server
    /// from before moderation answers with an error.
    pub fn refresh_banned(&mut self, server_id: Uuid) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        conn.banned = None;
        conn.send(PartyRequest::ListBanned)
    }

    /// Delete one stored message of `thread` (a channel or DM thread id). It
    /// changes on screen once the server has done it.
    pub fn delete_message(&self, server_id: Uuid, thread: Uuid, seq: u64) -> Result<()> {
        if seq == 0 {
            bail!("this message has not reached the server yet");
        }
        self.conn(server_id)?
            .send(PartyRequest::DeleteMessage { thread, seq })
    }

    /// Refresh `PartyServerConn::files` and `quota`.
    pub fn refresh_files(&self, server_id: Uuid) -> Result<()> {
        let conn = self.conn(server_id)?;
        conn.send(PartyRequest::ListFiles)?;
        conn.send(PartyRequest::FetchQuota)
    }

    /// Delete one share of a file (its uploader, or an admin).
    pub fn delete_file(&self, server_id: Uuid, hash: String, location: Uuid) -> Result<()> {
        self.conn(server_id)?.send(PartyRequest::DeleteFile {
            hash,
            channel: location,
        })
    }

    /// Post a file you already hold into another location without re-uploading.
    /// `from` is where you are sharing it from (the source of your right to).
    pub fn share_file(
        &mut self,
        server_id: Uuid,
        hash: String,
        from: Uuid,
        target: UploadTarget,
    ) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let thread = match target {
            UploadTarget::Channel(id) => id,
            UploadTarget::Dm(to) => dm_thread_id(conn.member_id.unwrap_or_default(), to),
        };
        // Answered like a post, so it takes its place in the reply order.
        conn.awaiting.push_back(AwaitingReply::Send {
            thread,
            shown: None,
        });
        let sent = conn.send(PartyRequest::ShareFile { hash, from, target });
        if sent.is_err() {
            conn.awaiting.pop_back();
        }
        sent
    }

    /// Change what a shared file grants, by default (`member: None`) or for one
    /// member. The server refuses anything the caller does not hold.
    pub fn set_file_permissions(
        &self,
        server_id: Uuid,
        hash: String,
        location: Uuid,
        member: Option<Uuid>,
        perms: FilePermissions,
    ) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::SetFilePermissions {
                hash,
                location,
                member,
                perms,
            })
    }

    /// Refresh `PartyServerConn::audit`.
    pub fn refresh_audit(&self, server_id: Uuid, limit: u32) -> Result<()> {
        self.conn(server_id)?
            .send(PartyRequest::FetchAuditLog { limit })
    }

    /// This client's role on a server, or `None` before the directory arrives.
    pub fn my_role(&self, server_id: Uuid) -> Option<Role> {
        let conn = self.servers.get(&server_id)?;
        let me = conn.member_id?;
        conn.members.iter().find(|m| m.id == me).map(|m| m.role)
    }

    /// Clear the last governance notice once the UI has shown it.
    pub fn clear_notice(&mut self, server_id: Uuid) {
        if let Some(conn) = self.servers.get_mut(&server_id) {
            conn.last_notice = None;
        }
    }

    fn conn(&self, server_id: Uuid) -> Result<&PartyServerConn> {
        self.servers
            .get(&server_id)
            .ok_or_else(|| anyhow!("unknown server"))
    }

    fn conn_mut(&mut self, server_id: Uuid) -> Result<&mut PartyServerConn> {
        self.servers
            .get_mut(&server_id)
            .ok_or_else(|| anyhow!("unknown server"))
    }

    /// Upload a file to a channel (shown locally right away).
    pub fn send_file(
        &mut self,
        server_id: Uuid,
        channel: Uuid,
        name: String,
        mime: String,
        data: Vec<u8>,
    ) -> Result<()> {
        self.upload(server_id, UploadTarget::Channel(channel), name, mime, data)
    }

    /// Upload a file as a direct message, like [`send_file`](Self::send_file).
    pub fn send_file_dm(
        &mut self,
        server_id: Uuid,
        to: Uuid,
        name: String,
        mime: String,
        data: Vec<u8>,
    ) -> Result<()> {
        self.upload(server_id, UploadTarget::Dm(to), name, mime, data)
    }

    /// Small files go inline in one request; larger ones (one frame is bounded
    /// by `MAX_PACKET_SIZE`) are offered and streamed.
    fn upload(
        &mut self,
        server_id: Uuid,
        target: UploadTarget,
        name: String,
        mime: String,
        data: Vec<u8>,
    ) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let me = conn.me()?;
        let thread = match target {
            UploadTarget::Channel(channel) => channel,
            UploadTarget::Dm(to) => dm_thread_id(me, to),
        };
        let shown = outgoing(
            me,
            thread,
            MessagePayload::File(file_meta(&name, &mime, &data)?),
        );
        if data.len() <= MAX_INLINE_FILE_BYTES {
            let req = match target {
                UploadTarget::Channel(channel) => PartyRequest::PostFile {
                    channel,
                    name,
                    mime,
                    data,
                },
                UploadTarget::Dm(to) => PartyRequest::SendFileDm {
                    to,
                    name,
                    mime,
                    data,
                },
            };
            return conn.send_shown(thread, shown, req);
        }
        let req = PartyRequest::StartUpload {
            name,
            mime,
            size: data.len() as u64,
            target,
        };
        conn.offer_upload(thread, shown, req, data)
    }

    /// Request a stored file's bytes by content hash (the server access-checks
    /// it). The receiver resolves when `poll_events` drains the reply, or errors
    /// if the connection drops first.
    pub fn request_download(
        &mut self,
        server_id: Uuid,
        hash: String,
    ) -> Result<oneshot::Receiver<Result<Vec<u8>, String>>> {
        let conn = self.conn_mut(server_id)?;
        let (tx, rx) = oneshot::channel();
        // A file known to be past the inline limit must be streamed; unknown
        // sizes take the single-frame path.
        let size = conn
            .files
            .iter()
            .find(|f| f.hash == hash)
            .map(|f| f.size)
            .or_else(|| {
                conn.messages
                    .values()
                    .flatten()
                    .find_map(|env| match &env.payload {
                        MessagePayload::File(f) if f.hash == hash => Some(f.size),
                        _ => None,
                    })
            })
            .unwrap_or(0);
        if size > MAX_INLINE_FILE_BYTES as u64 {
            conn.chunked_downloads.insert(
                hash.clone(),
                ChunkedDownload {
                    data: Vec::with_capacity(size.min(1 << 20) as usize),
                    tx,
                },
            );
            conn.send(PartyRequest::DownloadChunk { hash, offset: 0 })?;
            return Ok(rx);
        }
        conn.pending_downloads.insert(hash.clone(), tx);
        conn.send(PartyRequest::DownloadFile { hash })?;
        Ok(rx)
    }

    /// Request a channel's durable history (once per connection).
    pub fn fetch_history(&mut self, server_id: Uuid, channel: Uuid) -> Result<()> {
        self.conn_mut(server_id)?
            .request_history_once(channel, None);
        Ok(())
    }

    /// Fetch the messages before the oldest loaded one, for a reader going back.
    pub fn fetch_earlier(&mut self, server_id: Uuid, target: UploadTarget) -> Result<()> {
        let conn = self.conn_mut(server_id)?;
        let (thread, dm_peer) = match target {
            UploadTarget::Channel(channel) => (channel, None),
            UploadTarget::Dm(peer) => (dm_thread_id(conn.me()?, peer), Some(peer)),
        };
        conn.request_earlier(thread, dm_peer);
        Ok(())
    }

    /// Drain incoming events from every connection. Call from the UI loop.
    pub fn poll_events(&mut self) {
        self.poll_events_at(std::time::Instant::now());
    }

    fn poll_events_at(&mut self, now: std::time::Instant) {
        for conn in self.servers.values_mut() {
            loop {
                match conn.incoming_rx.try_recv() {
                    Ok(Incoming::Response(resp)) => {
                        conn.pulse.last_sign = now;
                        conn.pulse.probed = None;
                        apply(conn, resp)
                    }
                    Ok(Incoming::Disconnected) => conn.mark_disconnected(),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        conn.mark_disconnected();
                        break;
                    }
                }
            }
            conn.check_pulse(now);
        }
    }

    pub fn server(&self, server_id: Uuid) -> Option<&PartyServerConn> {
        self.servers.get(&server_id)
    }

    /// Clear a server's last error (no-op for an unknown server).
    pub fn clear_server_error(&mut self, server_id: Uuid) {
        if let Some(conn) = self.servers.get_mut(&server_id) {
            conn.last_error = None;
        }
    }

    /// Leave a community: drop the connection (its task exits, pending downloads
    /// error) and its local state. The membership stays server-side. Returns
    /// whether a server was removed.
    pub fn remove_server(&mut self, server_id: Uuid) -> bool {
        self.servers.remove(&server_id).is_some()
    }

    /// A joined community with one public channel and no network behind it,
    /// for shell tests (the TUI's). Returns its id, the channel's id, the
    /// requests it would send, and a handle that keeps it "connected" while
    /// held (its connection counts as closed once that is dropped).
    #[cfg(any(test, feature = "test-support"))]
    pub fn add_joined_server_for_test(
        &mut self,
        address: &str,
    ) -> (
        Uuid,
        Uuid,
        mpsc::UnboundedReceiver<PartyRequest>,
        Box<dyn std::any::Any>,
    ) {
        let (outgoing_tx, outgoing_rx) = mpsc::unbounded_channel();
        let (incoming_tx, incoming_rx) = mpsc::unbounded_channel();
        let channel = Uuid::new_v4();
        let conn = PartyServerConn {
            address: address.to_string(),
            username: "me".to_string(),
            server_name: address.to_string(),
            server_fingerprint: "FP".to_string(),
            member_id: Some(Uuid::new_v4()),
            status: PartyStatus::Joined,
            channels: vec![messenger_core::party::ChannelInfo {
                id: channel,
                name: "general".to_string(),
                kind: messenger_core::party::ChannelKind::Public,
                members: Vec::new(),
            }],
            members: Vec::new(),
            messages: HashMap::new(),
            last_error: None,
            last_notice: None,
            files: Vec::new(),
            quota: None,
            audit: Vec::new(),
            banned: None,
            deletions_seen: 0,
            history_requested: HashSet::new(),
            history_asks: VecDeque::new(),
            history_exhausted: HashSet::new(),
            awaiting: VecDeque::new(),
            in_doubt: Vec::new(),
            pulse: Pulse::new(None),
            outgoing_tx,
            incoming_rx,
            pending_downloads: HashMap::new(),
            chunked_downloads: HashMap::new(),
            rejoin_password: None,
            rejoin_known: false,
            password_proven: false,
            was_joined: false,
            reconnect: ReconnectState::default(),
        };
        let id = Uuid::new_v4();
        self.servers.insert(id, conn);
        (id, channel, outgoing_rx, Box::new(incoming_tx))
    }

    /// Test helper: the connection a test set up, to give it members or files.
    #[cfg(any(test, feature = "test-support"))]
    pub fn server_mut_for_test(&mut self, id: Uuid) -> Option<&mut PartyServerConn> {
        self.servers.get_mut(&id)
    }

    pub fn server_ids(&self) -> Vec<Uuid> {
        self.servers.keys().copied().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }
}

/// The optimistic copy of an outgoing message (seq 0 until confirmed).
fn outgoing(sender: Uuid, thread: Uuid, payload: MessagePayload) -> Envelope {
    Envelope {
        tier: TrustTier::Administered,
        sender,
        channel: thread,
        seq: 0,
        timestamp: current_timestamp_millis(),
        payload,
    }
}

/// The [`FileMeta`] for an upload. Only the server's hard ceiling is refused;
/// anything past the inline limit is streamed.
fn file_meta(name: &str, mime: &str, data: &[u8]) -> Result<FileMeta> {
    if data.len() as u64 > MAX_PARTY_FILE_BYTES {
        return Err(anyhow!(
            "file is too large to share here (max {})",
            messenger_core::util::format_size(MAX_PARTY_FILE_BYTES)
        ));
    }
    Ok(FileMeta {
        hash: blob_hash(data),
        name: name.to_string(),
        size: data.len() as u64,
        mime: mime.to_string(),
    })
}

/// Fail every in-flight download so no caller hangs.
fn fail_pending_downloads(conn: &mut PartyServerConn, reason: &str) {
    for (_, tx) in conn.pending_downloads.drain() {
        let _ = tx.send(Err(reason.to_string()));
    }
    for (_, state) in conn.chunked_downloads.drain() {
        let _ = state.tx.send(Err(reason.to_string()));
    }
}

/// Hand downloaded bytes to their waiter, verified against the requested hash:
/// the hash the server echoed proves nothing about the bytes attached to it.
fn deliver_verified(tx: oneshot::Sender<Result<Vec<u8>, String>>, hash: &str, data: Vec<u8>) {
    let actual = blob_hash(&data);
    let _ = if actual == hash {
        tx.send(Ok(data))
    } else {
        tracing::error!(
            expected = %hash,
            actual = %actual,
            "community server returned bytes that do not match the requested content hash"
        );
        tx.send(Err(HASH_MISMATCH.to_string()))
    };
}

/// Request history for every visible thread not yet asked about. Runs after
/// `Joined`, `Channels` and `Members`: channels decide which channels exist,
/// members which DM threads do, and any of the three can complete the picture.
fn seed_history(conn: &mut PartyServerConn) {
    let Some(me) = conn.member_id else {
        return; // the server refuses history until we have joined
    };
    let channels: Vec<Uuid> = conn.channels.iter().map(|c| c.id).collect();
    for ch in channels {
        conn.request_history_once(ch, None);
    }
    let peers: Vec<Uuid> = conn
        .members
        .iter()
        .map(|m| m.id)
        .filter(|id| *id != me)
        .collect();
    for peer in peers {
        conn.request_history_once(dm_thread_id(me, peer), Some(peer));
    }
}

/// Apply one server response to a connection's state.
fn apply(conn: &mut PartyServerConn, resp: PartyResponse) {
    match resp {
        PartyResponse::Joined {
            member_id,
            server_name,
            ..
        } => {
            conn.member_id = Some(member_id);
            conn.server_name = server_name;
            conn.status = PartyStatus::Joined;
            conn.was_joined = true;
            conn.reconnect = ReconnectState::default();
            seed_history(conn);
        }
        PartyResponse::JoinRejected { reason } => {
            conn.status = PartyStatus::Rejected(reason);
            conn.reconnect = ReconnectState::default();
            conn.rejoin_password = None;
            conn.rejoin_known = false;
        }
        PartyResponse::Members(members) => {
            conn.members = members;
            forget_spent_claim_token(conn);
            seed_history(conn);
        }
        PartyResponse::Channels(channels) => {
            conn.channels = channels;
            seed_history(conn);
        }
        PartyResponse::Message(env) => {
            // Seq 0 is our "unconfirmed send" sentinel; an honest server never
            // sends it, and a planted one would make `ActionFailed` retract the
            // wrong row.
            if env.seq == 0 {
                tracing::warn!(
                    channel = %env.channel,
                    "server sent an envelope with sequence 0; ignoring it"
                );
                return;
            }
            if env.is_deleted() && conn.apply_deletion(&env) {
                return;
            }
            let thread = conn.messages.entry(env.channel).or_default();
            // Deduplicate against a racing history page by seq. Confirmed
            // envelopes are in ascending order, so a seq above the newest is new
            // without a scan (PERF-05).
            let newest = thread.iter().rev().find(|e| e.seq != 0).map(|e| e.seq);
            if newest.is_none_or(|n| env.seq > n) || !thread.iter().any(|e| e.seq == env.seq) {
                thread.push(env);
            }
        }
        PartyResponse::History(page) => {
            conn.apply_history(page);
            conn.settle_in_doubt();
        }
        PartyResponse::MessagePosted { seq, .. } => conn.confirm_oldest(seq),
        PartyResponse::ActionFailed { reason, .. } => {
            let retracted = conn.retract_oldest();
            conn.last_error = Some(if retracted {
                format!("Not sent: {reason}")
            } else {
                reason
            });
        }
        // Unsolicited/duplicate data has no waiter and is dropped.
        PartyResponse::FileData { hash, data } => {
            if let Some(tx) = conn.pending_downloads.remove(&hash) {
                deliver_verified(tx, &hash, data);
            }
        }
        // Only the not-hash-correlated download error fails in-flight downloads;
        // any other error (a refused channel name) must not cancel them.
        PartyResponse::Error(message) => {
            if message == UNKNOWN_FILE_ERROR {
                fail_pending_downloads(conn, &message);
            }
            conn.last_error = Some(message);
        }
        // The channel list is per member, so the server nudges and each client
        // fetches its own view.
        PartyResponse::DirectoryChanged => {
            let _ = conn.send(PartyRequest::ListChannels);
            let _ = conn.send(PartyRequest::ListMembers);
        }
        PartyResponse::UploadReady { upload, chunk_size } => {
            conn.stream_accepted_upload(upload, chunk_size)
        }
        PartyResponse::FileChunk {
            hash,
            offset,
            total,
            data,
        } => {
            let Some(state) = conn.chunked_downloads.get_mut(&hash) else {
                return; // unsolicited, or already completed/failed
            };
            // Out of order, or more than any server may store / than announced:
            // fail rather than assemble something wrong or buffer on its say-so.
            let grown = state.data.len() as u64 + data.len() as u64;
            let refusal = if offset != state.data.len() as u64 {
                Some("the server sent file data out of order")
            } else if total > MAX_PARTY_FILE_BYTES || grown > total {
                Some("the server sent more file data than the file can hold")
            } else {
                None
            };
            if let Some(reason) = refusal {
                if let Some(state) = conn.chunked_downloads.remove(&hash) {
                    let _ = state.tx.send(Err(reason.to_string()));
                }
                return;
            }
            state.data.extend_from_slice(&data);
            let received = state.data.len() as u64;
            if received < total && !data.is_empty() {
                let _ = conn.send(PartyRequest::DownloadChunk {
                    hash: hash.clone(),
                    offset: received,
                });
                return;
            }
            if let Some(state) = conn.chunked_downloads.remove(&hash) {
                deliver_verified(state.tx, &hash, state.data);
            }
        }
        PartyResponse::Files(files) => {
            // Only a full listing may be truncated; page on only then, since an
            // older server cannot decode the paged request (audit SRV-01).
            let full = files.len() >= messenger_core::party::MAX_FILE_LISTING;
            conn.files = files;
            if full {
                let offset = u32::try_from(conn.files.len()).unwrap_or(u32::MAX);
                let _ = conn.send(PartyRequest::ListFilesPage { offset });
            }
        }
        PartyResponse::FilesPage {
            files,
            offset,
            next,
        } => {
            // A stale page (the list was refreshed meanwhile) is dropped.
            if offset as usize == conn.files.len() {
                conn.files.extend(files);
                if let Some(next) = next {
                    let _ = conn.send(PartyRequest::ListFilesPage { offset: next });
                }
            }
        }
        PartyResponse::Quota(quota) => conn.quota = Some(quota),
        PartyResponse::AuditLog(entries) => conn.audit = entries,
        PartyResponse::Banned(members) => conn.banned = Some(members),
        PartyResponse::Ok(message) => conn.last_notice = Some(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_core::party::{
        take_history_page, take_newest_history_page, DELETED_MESSAGE_TEXT, HISTORY_PAGE_BYTES,
    };

    /// A manager with one server connection wired to test channels.
    struct Fx {
        mgr: PartyManager,
        id: Uuid,
        tx: mpsc::UnboundedSender<Incoming>,
        out: mpsc::UnboundedReceiver<PartyRequest>,
    }

    impl Fx {
        fn new() -> Self {
            let (outgoing_tx, out) = mpsc::unbounded_channel();
            let (tx, incoming_rx) = mpsc::unbounded_channel();
            let conn = PartyServerConn::new(
                "127.0.0.1:12345",
                "alice",
                "FP".to_string(),
                outgoing_tx,
                incoming_rx,
                None,
            );
            let mut mgr = PartyManager::new();
            let id = Uuid::new_v4();
            mgr.servers.insert(id, conn);
            Self { mgr, id, tx, out }
        }

        /// A connection that has joined as a fresh member id.
        fn joined() -> (Self, Uuid) {
            let mut fx = Self::new();
            let me = Uuid::new_v4();
            let conn = fx.mgr.servers.get_mut(&fx.id).unwrap();
            conn.member_id = Some(me);
            conn.was_joined = true;
            (fx, me)
        }

        /// Deliver a server response and poll it in.
        fn respond(&mut self, resp: PartyResponse) {
            self.tx.send(Incoming::Response(resp)).unwrap();
            self.mgr.poll_events();
        }

        fn conn(&self) -> &PartyServerConn {
            self.mgr.server(self.id).unwrap()
        }

        fn conn_mut(&mut self) -> &mut PartyServerConn {
            self.mgr.servers.get_mut(&self.id).unwrap()
        }

        fn thread(&self, channel: Uuid) -> &Vec<Envelope> {
            &self.conn().messages[&channel]
        }

        fn thread_is_empty(&self, channel: Uuid) -> bool {
            self.conn()
                .messages
                .get(&channel)
                .is_none_or(|t| t.is_empty())
        }

        /// Every request emitted so far.
        fn sent(&mut self) -> Vec<PartyRequest> {
            std::iter::from_fn(|| self.out.try_recv().ok()).collect()
        }

        fn download(&mut self, hash: &str) -> oneshot::Receiver<Result<Vec<u8>, String>> {
            self.mgr
                .request_download(self.id, hash.to_string())
                .unwrap()
        }

        fn send_file(&mut self, channel: Uuid, name: &str, data: Vec<u8>) -> Result<()> {
            self.mgr
                .send_file(self.id, channel, name.into(), "x".into(), data)
        }

        /// Put a file message of `size` into history so a download knows its size.
        fn known_file(&mut self, channel: Uuid, hash: &str, size: u64) {
            self.conn_mut()
                .messages
                .entry(channel)
                .or_default()
                .push(Envelope {
                    tier: TrustTier::Administered,
                    sender: Uuid::new_v4(),
                    channel,
                    seq: 1,
                    timestamp: 1,
                    payload: MessagePayload::File(FileMeta {
                        hash: hash.to_string(),
                        name: "big.bin".into(),
                        size,
                        mime: "application/octet-stream".into(),
                    }),
                });
        }
    }

    fn envelope(channel: Uuid, sender: Uuid, seq: u64, text: &str) -> Envelope {
        Envelope {
            tier: TrustTier::Administered,
            sender,
            channel,
            seq,
            timestamp: 1,
            payload: MessagePayload::Text(text.to_string()),
        }
    }

    fn general(id: Uuid) -> PartyResponse {
        PartyResponse::Channels(vec![ChannelInfo {
            id,
            name: "general".to_string(),
            kind: ChannelKind::Public,
            members: Vec::new(),
        }])
    }

    fn joined_as(member_id: Uuid) -> PartyResponse {
        PartyResponse::Joined {
            member_id,
            server_name: "Srv".to_string(),
            tier: TrustTier::Administered,
        }
    }

    fn member(id: Uuid, username: &str) -> MemberInfo {
        MemberInfo {
            id,
            username: username.to_string(),
            online: true,
            role: Role::Member,
        }
    }

    fn failed(channel: Uuid, reason: &str) -> PartyResponse {
        PartyResponse::ActionFailed {
            channel,
            reason: reason.to_string(),
        }
    }

    fn posted(channel: Uuid, seq: u64) -> PartyResponse {
        PartyResponse::MessagePosted { channel, seq }
    }

    fn ready(upload: Uuid, chunk_size: u32) -> PartyResponse {
        PartyResponse::UploadReady { upload, chunk_size }
    }

    #[test]
    fn poll_applies_join_directory_and_messages() {
        let mut fx = Fx::new();
        let me = Uuid::new_v4();
        let channel = Uuid::new_v4();

        fx.respond(general(channel));
        fx.respond(joined_as(me));
        fx.respond(PartyResponse::Members(vec![member(me, "alice")]));
        fx.respond(PartyResponse::Message(envelope(channel, me, 1, "hi")));

        let conn = fx.conn();
        assert_eq!(conn.status, PartyStatus::Joined);
        assert_eq!(conn.member_id, Some(me));
        assert_eq!(conn.server_name, "Srv");
        assert_eq!(conn.channels.len(), 1);
        assert_eq!(conn.members.len(), 1);
        assert_eq!(conn.messages.get(&channel).map(|m| m.len()), Some(1));
    }

    #[test]
    fn join_rejection_is_surfaced() {
        let mut fx = Fx::new();
        fx.respond(PartyResponse::JoinRejected {
            reason: "wrong password".to_string(),
        });
        assert_eq!(
            fx.conn().status,
            PartyStatus::Rejected("wrong password".to_string())
        );
    }

    #[test]
    fn post_appends_locally_and_emits_request() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        fx.mgr.post(fx.id, channel, "hello".to_string()).unwrap();

        let msgs = fx.thread(channel);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].payload, MessagePayload::Text("hello".to_string()));
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::PostMessage {
                channel,
                text: "hello".into()
            }
        );
    }

    #[test]
    fn post_before_join_fails() {
        let mut fx = Fx::new();
        assert!(fx.mgr.post(fx.id, Uuid::new_v4(), "x".to_string()).is_err());
    }

    #[test]
    fn send_dm_appends_locally_and_emits_request() {
        let (mut fx, _) = Fx::joined();
        let peer = Uuid::new_v4();
        fx.mgr.send_dm(fx.id, peer, "hi".to_string()).unwrap();

        let dm = fx.mgr.dm_messages(fx.id, peer);
        assert_eq!(dm.len(), 1);
        assert_eq!(dm[0].payload, MessagePayload::Text("hi".to_string()));
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::SendDm {
                to: peer,
                text: "hi".into()
            }
        );
    }

    #[test]
    fn create_channel_emits_request() {
        let mut fx = Fx::new();
        fx.mgr.create_channel(fx.id, "random".to_string()).unwrap();
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::CreateChannel {
                name: "random".into()
            }
        );
    }

    #[test]
    fn send_file_appends_optimistically_and_emits_postfile() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        let data = b"\x89PNG fake image bytes".to_vec();
        fx.mgr
            .send_file(
                fx.id,
                channel,
                "photo.png".to_string(),
                "image/png".to_string(),
                data.clone(),
            )
            .unwrap();

        // Optimistic local append is a File message with the content hash/size.
        let msgs = fx.thread(channel);
        assert_eq!(msgs.len(), 1);
        match &msgs[0].payload {
            MessagePayload::File(f) => {
                assert_eq!(f.name, "photo.png");
                assert_eq!(f.size, data.len() as u64);
                assert_eq!(f.hash, blob_hash(&data));
            }
            other => panic!("expected a File payload, got {other:?}"),
        }
        match fx.out.try_recv().unwrap() {
            PartyRequest::PostFile {
                channel: c,
                name,
                data: sent,
                ..
            } => {
                assert_eq!(c, channel);
                assert_eq!(name, "photo.png");
                assert_eq!(sent, data);
            }
            other => panic!("expected PostFile, got {other:?}"),
        }
    }

    #[test]
    fn oversized_file_upload_is_rejected_without_side_effects() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        // Past the server's ceiling, not merely the inline limit.
        let too_big = vec![0u8; MAX_PARTY_FILE_BYTES as usize + 1];
        assert!(
            fx.send_file(channel, "big.bin", too_big).is_err(),
            "a file past the server ceiling must be rejected"
        );
        assert!(!fx.conn().messages.contains_key(&channel));
        assert!(fx.out.try_recv().is_err());
    }

    /// A file too large for one frame is offered first and streamed only once
    /// the server accepts it.
    #[test]
    fn a_large_file_is_offered_first_then_streamed_in_chunks() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        let payload: Vec<u8> = (0..(MAX_INLINE_FILE_BYTES + 1234))
            .map(|i| (i % 253) as u8)
            .collect();
        fx.send_file(channel, "big.bin", payload.clone()).unwrap();

        match fx.out.try_recv().unwrap() {
            PartyRequest::StartUpload { size, target, .. } => {
                assert_eq!(size, payload.len() as u64);
                assert_eq!(target, UploadTarget::Channel(channel));
            }
            other => panic!("expected StartUpload, got {other:?}"),
        }
        assert!(
            fx.out.try_recv().is_err(),
            "nothing streams before acceptance"
        );
        assert_eq!(fx.thread(channel).len(), 1, "already on screen");

        let upload = Uuid::new_v4();
        fx.respond(ready(upload, PARTY_CHUNK_BYTES as u32));

        let mut streamed = Vec::new();
        let mut finished = false;
        for req in fx.sent() {
            match req {
                PartyRequest::UploadChunk { upload: u, data } => {
                    assert_eq!(u, upload);
                    assert!(data.len() <= PARTY_CHUNK_BYTES);
                    streamed.extend_from_slice(&data);
                }
                PartyRequest::FinishUpload { upload: u } => {
                    assert_eq!(u, upload);
                    finished = true;
                }
                other => panic!("unexpected request during streaming: {other:?}"),
            }
        }
        assert_eq!(streamed, payload, "every byte arrives, in order");
        assert!(finished, "the upload is finished, not left open");
    }

    /// A refused offer must drop its bytes, not stream them under the next id.
    #[test]
    fn a_refused_upload_offer_does_not_stream_into_the_next_upload() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        let big = MAX_INLINE_FILE_BYTES + 1;

        fx.send_file(channel, "refused.bin", vec![1u8; big])
            .unwrap();
        fx.respond(failed(channel, "over quota"));
        fx.send_file(channel, "wanted.bin", vec![2u8; big]).unwrap();
        let upload = Uuid::new_v4();
        fx.respond(ready(upload, PARTY_CHUNK_BYTES as u32));

        let mut streamed = Vec::new();
        for req in fx.sent() {
            if let PartyRequest::UploadChunk { upload: u, data } = req {
                assert_eq!(u, upload);
                streamed.extend(data);
            }
        }
        assert_eq!(streamed.len(), big);
        assert!(
            streamed.iter().all(|b| *b == 2),
            "the refused file's bytes were streamed under the accepted upload"
        );
        assert_eq!(
            fx.thread(channel).len(),
            1,
            "only the accepted upload stays on screen"
        );
    }

    #[test]
    fn a_tiny_upload_chunk_size_from_the_server_is_bounded() {
        let (mut fx, _) = Fx::joined();
        let size = MAX_INLINE_FILE_BYTES + 1;
        fx.send_file(Uuid::new_v4(), "f.bin", vec![9u8; size])
            .unwrap();
        fx.respond(ready(Uuid::new_v4(), 0));
        let mut chunks = 0usize;
        let mut bytes = 0usize;
        for req in fx.sent() {
            if let PartyRequest::UploadChunk { data, .. } = req {
                chunks += 1;
                bytes += data.len();
            }
        }
        assert_eq!(bytes, size, "every byte is still sent");
        assert!(
            chunks <= size / (16 * 1024) + 1,
            "{chunks} requests queued for one {size}-byte file"
        );
    }

    #[test]
    fn request_download_resolves_when_filedata_arrives() {
        let (mut fx, _) = Fx::joined();
        let data = b"downloaded file contents".to_vec();
        let hash = blob_hash(&data);

        let mut rx = fx.download(&hash);
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::DownloadFile { hash: hash.clone() }
        );
        assert!(rx.try_recv().is_err(), "pending before the response");

        fx.respond(PartyResponse::FileData {
            hash,
            data: data.clone(),
        });
        assert_eq!(rx.try_recv().unwrap(), Ok(data));
    }

    /// Content addressing is the integrity check: mismatched bytes are refused.
    #[tokio::test]
    async fn a_download_whose_bytes_do_not_match_its_hash_is_refused() {
        let mut fx = Fx::new();
        let hash = blob_hash(b"the real file");
        let rx = fx.download(&hash);
        fx.respond(PartyResponse::FileData {
            hash,
            data: b"something else entirely".to_vec(),
        });
        let err = rx
            .await
            .expect("the waiter is completed")
            .expect_err("mismatched bytes must not be handed to the caller");
        assert!(err.contains("does not match"), "{err}");
    }

    #[test]
    fn a_large_download_is_reassembled_from_chunks() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        // Past the inline limit, which is what makes this a chunked download.
        let payload: Vec<u8> = (0..(MAX_INLINE_FILE_BYTES + 500))
            .map(|i| (i % 199) as u8)
            .collect();
        let hash = blob_hash(&payload);
        fx.known_file(channel, &hash, payload.len() as u64);

        let mut rx = fx.download(&hash);
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::DownloadChunk {
                hash: hash.clone(),
                offset: 0
            }
        );

        // Feed it back one chunk at a time, following the offsets it asks for.
        let total = payload.len() as u64;
        let mut offset = 0usize;
        while offset < payload.len() {
            let end = (offset + PARTY_CHUNK_BYTES).min(payload.len());
            fx.respond(PartyResponse::FileChunk {
                hash: hash.clone(),
                offset: offset as u64,
                total,
                data: payload[offset..end].to_vec(),
            });
            offset = end;
            if offset < payload.len() {
                match fx.out.try_recv().unwrap() {
                    PartyRequest::DownloadChunk { offset: next, .. } => {
                        assert_eq!(next, offset as u64, "asks for exactly what it is missing");
                    }
                    other => panic!("expected the next DownloadChunk, got {other:?}"),
                }
            }
        }
        assert_eq!(rx.try_recv().unwrap(), Ok(payload));
    }

    #[test]
    fn an_out_of_order_chunk_fails_the_download() {
        let (mut fx, _) = Fx::joined();
        let hash = "abc123".to_string();
        let (otx, mut rx) = oneshot::channel();
        fx.conn_mut().chunked_downloads.insert(
            hash.clone(),
            ChunkedDownload {
                data: Vec::new(),
                tx: otx,
            },
        );
        fx.respond(PartyResponse::FileChunk {
            hash,
            offset: 999, // not where we are
            total: 4096,
            data: vec![1, 2, 3],
        });
        assert_eq!(
            rx.try_recv().unwrap(),
            Err("the server sent file data out of order".to_string())
        );
    }

    #[test]
    fn a_download_claiming_more_than_the_server_ceiling_is_refused() {
        let (mut fx, _) = Fx::joined();
        let hash = "ab".repeat(32);
        fx.known_file(Uuid::new_v4(), &hash, MAX_PARTY_FILE_BYTES);
        let mut rx = fx.download(&hash);
        fx.respond(PartyResponse::FileChunk {
            hash,
            offset: 0,
            total: MAX_PARTY_FILE_BYTES * 1000,
            data: vec![0u8; 1024],
        });
        assert!(
            matches!(rx.try_recv(), Ok(Err(_))),
            "the client kept downloading toward an impossible size"
        );
    }

    #[test]
    fn request_download_fails_when_the_server_reports_an_error() {
        let (mut fx, _) = Fx::joined();
        let mut rx = fx.download("deadbeef");
        fx.respond(PartyResponse::Error("unknown file".to_string()));
        assert_eq!(rx.try_recv().unwrap(), Err("unknown file".to_string()));
    }

    /// TUI-08 / APP-10: a server that accepts the connection and then says
    /// nothing used to hold the caller — the TUI's whole UI loop — for as long
    /// as the OS cared to wait. The dial gives up after
    /// `PARTY_CONNECT_TIMEOUT`, with an error that says so.
    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_is_given_up_on() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (_held, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let key = messenger_core::core::generate_rsa_keypair(messenger_core::RSA_KEY_BITS).unwrap();
        let started = tokio::time::Instant::now();
        let err = match PartyManager::dial(&address, &key, None).await {
            Ok(_) => panic!("a silent server was treated as answering"),
            Err(e) => e.to_string(),
        };
        // Either bound may fire first — the handshake's own or the dial's —
        // and both are 15 s; what matters is that it ends, and says why.
        assert!(
            err.contains("15 seconds") || err.contains("timeout (15s)"),
            "{err}"
        );
        assert!(started.elapsed() <= PARTY_CONNECT_TIMEOUT + std::time::Duration::from_secs(1));
    }

    /// Errors carry no request id; an unrelated one must not fail a download.
    #[test]
    fn an_unrelated_server_error_does_not_fail_a_download() {
        let (mut fx, _) = Fx::joined();
        let mut rx = fx.download("deadbeef");
        fx.respond(PartyResponse::Error("channel name is taken".to_string()));
        assert!(rx.try_recv().is_err(), "the download is still in flight");
        assert_eq!(
            fx.conn().last_error.as_deref(),
            Some("channel name is taken")
        );
    }

    #[test]
    fn remove_server_forgets_it_and_fails_inflight_downloads() {
        let (mut fx, _) = Fx::joined();
        let mut rx = fx.download("abc123");

        assert!(fx.mgr.remove_server(fx.id), "the server is removed");
        assert!(fx.mgr.server(fx.id).is_none());
        assert!(fx.mgr.server_ids().is_empty());
        assert!(
            rx.try_recv().is_err(),
            "pending download receivers error out on leave"
        );
        assert!(!fx.mgr.remove_server(fx.id), "removing again is a no-op");
    }

    #[test]
    fn history_merges_into_channel_messages() {
        let mut fx = Fx::new();
        let me = Uuid::new_v4();
        let channel = Uuid::new_v4();
        fx.respond(PartyResponse::History(vec![
            envelope(channel, me, 1, "one"),
            envelope(channel, me, 2, "two"),
        ]));
        assert_eq!(fx.thread(channel).len(), 2);
    }

    /// PERF-05: the merge stays correct (no duplicates, ascending, a broadcast
    /// racing a page) and linear for a 50k-message channel.
    #[test]
    fn paging_a_long_channel_is_linear_and_deduplicated() {
        let mut fx = Fx::new();
        let me = Uuid::new_v4();
        let channel = Uuid::new_v4();
        let started = std::time::Instant::now();
        let total = 50_000u64;
        for start in (1..=total).step_by(MAX_HISTORY_BATCH) {
            let end = (start + MAX_HISTORY_BATCH as u64 - 1).min(total);
            // A live broadcast of the page's last envelope arrives first.
            fx.respond(PartyResponse::Message(envelope(channel, me, end, "live")));
            let page = (start..=end)
                .map(|s| envelope(channel, me, s, "x"))
                .collect();
            fx.respond(PartyResponse::History(page));
        }
        let thread = fx.thread(channel);
        assert_eq!(thread.len() as u64, total);
        assert!(thread.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "merging {total} envelopes took {:?}",
            started.elapsed()
        );
    }

    /// SRV-01: a full `Files` reply may be truncated; only then page on.
    #[test]
    fn a_full_file_listing_is_continued_page_by_page() {
        let mut fx = Fx::new();
        let entry = |i: usize| FileEntry {
            hash: format!("{i:064x}"),
            name: format!("f{i}"),
            size: 1,
            mime: "text/plain".into(),
            uploader: Uuid::nil(),
            uploader_name: "a".into(),
            location: Uuid::nil(),
            location_name: "#general".into(),
            is_dm: false,
            shared_at: 1,
            can_delete: false,
            perms: Default::default(),
        };
        let max = messenger_core::party::MAX_FILE_LISTING;
        fx.sent();

        fx.respond(PartyResponse::Files(vec![entry(0)]));
        assert!(fx.out.try_recv().is_err(), "a short listing is complete");

        fx.respond(PartyResponse::Files((0..max).map(entry).collect()));
        assert_eq!(
            fx.out.try_recv().unwrap(),
            PartyRequest::ListFilesPage { offset: max as u32 }
        );

        fx.respond(PartyResponse::FilesPage {
            files: (max..max + 3).map(entry).collect(),
            offset: max as u32,
            next: None,
        });
        assert_eq!(fx.conn().files.len(), max + 3);
        assert!(
            fx.out.try_recv().is_err(),
            "the last page asks for nothing more"
        );
    }

    #[test]
    fn a_joined_connection_that_drops_schedules_a_rejoin() {
        let (mut fx, _) = Fx::joined();
        fx.conn_mut().status = PartyStatus::Joined;
        fx.conn_mut().rejoin_known = true;
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(fx.conn().reconnect_pending());
        // Not before its delay...
        assert!(fx.mgr.due_reconnects(std::time::Instant::now()).is_empty());
        // ...then once, against the pinned key.
        let later = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let plans = fx.mgr.due_reconnects(later);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].fingerprint, "FP");
        assert!(
            fx.mgr.due_reconnects(later).is_empty(),
            "one dial at a time"
        );
        // A failed dial backs off and stays pending.
        fx.mgr.reconnect_failed(fx.id, "connection refused");
        assert!(fx.conn().reconnect_pending());
        assert!(fx.mgr.due_reconnects(std::time::Instant::now()).is_empty());
        let much_later = std::time::Instant::now() + std::time::Duration::from_secs(120);
        assert_eq!(fx.mgr.due_reconnects(much_later).len(), 1);
    }

    #[test]
    fn an_owner_who_joined_with_the_claim_token_is_not_rejoined_with_it() {
        let (mut fx, me) = Fx::joined();
        fx.conn_mut().rejoin_password = Some("4c935a80f69c40959f371946984c38c4".into());
        fx.conn_mut().rejoin_known = true;
        fx.respond(PartyResponse::Joined {
            member_id: me,
            server_name: "Club".into(),
            tier: TrustTier::Administered,
        });
        assert!(
            fx.conn().rejoin_password.is_some(),
            "a password may be 32 hex characters too: the shape alone proves nothing"
        );
        fx.respond(PartyResponse::Members(vec![MemberInfo {
            id: me,
            username: "alice".into(),
            online: true,
            role: Role::Owner,
        }]));
        assert!(fx.conn().rejoin_password.is_none(), "the token is spent");
        assert!(fx.conn().password_to_remember().is_none());
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(
            fx.conn().reconnect_pending(),
            "the server knows its owner by their key"
        );
        // A server too old for that refuses, and is not asked again.
        fx.respond(PartyResponse::JoinRejected {
            reason: "incorrect server password".into(),
        });
        assert!(
            !fx.mgr.reconnect_now(fx.id),
            "the UI asks for the password instead"
        );
    }

    #[test]
    fn a_member_whose_password_is_hex_still_rejoins_on_its_own() {
        let (mut fx, me) = Fx::joined();
        fx.conn_mut().rejoin_password = Some("0123456789abcdef0123456789abcdef".into());
        fx.conn_mut().rejoin_known = true;
        fx.respond(PartyResponse::Members(vec![MemberInfo {
            id: me,
            username: "bob".into(),
            online: true,
            role: Role::Member,
        }]));
        fx.conn_mut().status = PartyStatus::Joined;
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(fx.conn().reconnect_pending());
    }

    /// A rejoin whose connection drops between the handshake and `Joined`
    /// (a server restart, a flap) keeps reconnecting: the new connection has
    /// no member id yet, but it is still a community we were in.
    #[test]
    fn a_rejoin_that_drops_before_joined_keeps_reconnecting() {
        let mut fx = Fx::new();
        fx.conn_mut().was_joined = true;
        fx.conn_mut().rejoin_known = true;
        fx.conn_mut().rejoin_password = Some("club-password".into());
        assert_eq!(fx.conn().member_id, None);
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(fx.conn().reconnect_pending());
        assert!(fx.mgr.reconnect_now(fx.id), "Rejoin needs no password");
    }

    /// A first join that never got in is not retried on its own (a typo'd
    /// address would be dialled forever).
    #[test]
    fn a_first_join_that_never_got_in_is_not_retried() {
        let mut fx = Fx::new();
        fx.conn_mut().rejoin_known = true;
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(!fx.conn().reconnect_pending());
    }

    /// A saved community is in the manager from launch: dialled at once,
    /// visible while unreachable, removable, and a changed key stays on it.
    #[test]
    fn a_saved_community_is_listed_and_dialled_by_the_reconnect_path() {
        let mut mgr = PartyManager::new();
        let id = mgr.add_saved("club.example", "alice", "Club", "PIN", Some("pw".into()));
        mgr.poll_events();
        let conn = mgr.server(id).unwrap();
        assert_eq!(conn.status, PartyStatus::Disconnected);
        assert_eq!(conn.server_name, "Club");
        assert!(conn.reconnect_pending());
        assert!(conn.joined_with_remembered_password());
        let plans = mgr.due_reconnects(std::time::Instant::now());
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].fingerprint, "PIN");
        mgr.reconnect_failed(id, "SECURITY: the server's key changed (expected PIN…)");
        let conn = mgr.server(id).unwrap();
        assert!(
            !conn.reconnect_pending(),
            "never retried into a changed key"
        );
        assert!(conn.last_error.as_deref().unwrap().starts_with("SECURITY"));
        assert!(
            mgr.remove_server(id),
            "an unreachable community can be left"
        );
    }

    /// A password that already got us in is never forgotten for its shape,
    /// even by an Owner.
    #[test]
    fn a_remembered_hex_password_of_an_owner_is_kept() {
        let (mut fx, me) = Fx::joined();
        fx.conn_mut().rejoin_password = Some("0123456789abcdef0123456789abcdef".into());
        fx.conn_mut().rejoin_known = true;
        fx.mgr.mark_password_proven(fx.id);
        fx.respond(PartyResponse::Members(vec![MemberInfo {
            id: me,
            username: "alice".into(),
            online: true,
            role: Role::Owner,
        }]));
        assert!(fx.conn().rejoin_password.is_some());
    }

    #[test]
    fn a_refused_join_is_never_retried_on_its_own() {
        let (mut fx, _) = Fx::joined();
        fx.conn_mut().rejoin_password = Some("guess".into());
        fx.respond(PartyResponse::JoinRejected {
            reason: "incorrect server password".into(),
        });
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(
            matches!(fx.conn().status, PartyStatus::Rejected(_)),
            "the reason stays on screen"
        );
        assert!(!fx.conn().reconnect_pending());
        assert!(
            fx.conn().rejoin_password.is_none(),
            "a refused password is not kept"
        );
        assert!(!fx.mgr.reconnect_now(fx.id));
    }

    #[test]
    fn a_changed_server_key_stops_the_retries() {
        let (mut fx, _) = Fx::joined();
        fx.conn_mut().status = PartyStatus::Joined;
        fx.conn_mut().rejoin_known = true;
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert!(fx.mgr.reconnect_now(fx.id));
        assert_eq!(fx.mgr.due_reconnects(std::time::Instant::now()).len(), 1);
        fx.mgr.reconnect_failed(
            fx.id,
            "SECURITY: this server's identity is not the one you verified",
        );
        assert!(!fx.conn().reconnect_pending());
        assert!(fx
            .conn()
            .last_error
            .as_deref()
            .unwrap()
            .starts_with("SECURITY"));
    }

    #[test]
    fn disconnect_marks_status() {
        let mut fx = Fx::new();
        fx.tx.send(Incoming::Disconnected).unwrap();
        fx.mgr.poll_events();
        assert_eq!(fx.conn().status, PartyStatus::Disconnected);
    }

    #[test]
    fn server_error_response_is_surfaced_not_dropped() {
        let mut fx = Fx::new();
        fx.respond(PartyResponse::Error("channel is locked".to_string()));
        assert_eq!(
            fx.conn().last_error.as_deref(),
            Some("channel is locked"),
            "a server Error reply must surface, not be silently dropped"
        );
        fx.mgr.clear_server_error(fx.id);
        assert!(
            fx.conn().last_error.is_none(),
            "a dismissed server error must be cleared"
        );
        // Clearing an unknown server is a harmless no-op.
        fx.mgr.clear_server_error(Uuid::new_v4());
    }

    #[test]
    fn last_error_set_and_cleared() {
        let mut mgr = PartyManager::new();
        assert!(mgr.last_error().is_none());
        mgr.set_last_error("connect failed".to_string());
        assert_eq!(mgr.last_error(), Some("connect failed"));
        mgr.clear_last_error();
        assert!(mgr.last_error().is_none());
    }

    /// `Joined` arrives before the channel list, so history must be seeded when
    /// the list (and members) arrive — and only once.
    #[test]
    fn history_is_requested_once_the_channel_list_arrives() {
        let mut fx = Fx::new();
        let me = Uuid::new_v4();
        let channel = Uuid::new_v4();
        let peer = Uuid::new_v4();

        // Exactly the order the server answers in.
        fx.respond(joined_as(me));
        fx.respond(general(channel));
        fx.respond(PartyResponse::Members(vec![
            member(me, "alice"),
            member(peer, "bob"),
        ]));

        let sent = fx.sent();
        assert!(
            sent.iter().any(
                |r| matches!(r, PartyRequest::FetchHistory { channel: c, .. } if *c == channel)
            ),
            "channel history must be fetched on join"
        );
        assert!(
            sent.iter()
                .any(|r| matches!(r, PartyRequest::FetchDmHistory { with, .. } if *with == peer)),
            "DM history must be fetched on join"
        );

        // A re-broadcast channel list must not refetch everything.
        fx.respond(general(channel));
        assert!(
            fx.out.try_recv().is_err(),
            "already-seeded threads must not be re-requested"
        );
    }

    /// Answer every history request for `channel` the way a server holding
    /// `stored` does, until none is left. `old` predates [`NEWEST_PAGE`].
    /// Returns how many requests it took.
    fn serve_history(fx: &mut Fx, channel: Uuid, stored: &[Envelope], old: bool) -> usize {
        let mut asked = 0;
        loop {
            let requests = fx.sent();
            if requests.is_empty() {
                return asked;
            }
            for r in requests {
                let PartyRequest::FetchHistory {
                    channel: c,
                    since_seq,
                } = r
                else {
                    continue;
                };
                assert_eq!(c, channel);
                asked += 1;
                let page = if since_seq == NEWEST_PAGE && !old {
                    take_newest_history_page(stored.iter().rev())
                } else {
                    take_history_page(stored.iter().filter(|e| e.seq > since_seq))
                };
                fx.respond(PartyResponse::History(page));
            }
        }
    }

    fn stored(channel: Uuid, sender: Uuid, seqs: std::ops::RangeInclusive<u64>) -> Vec<Envelope> {
        seqs.map(|seq| envelope(channel, sender, seq, &format!("m{seq}")))
            .collect()
    }

    fn seqs(fx: &Fx, channel: Uuid) -> Vec<u64> {
        fx.thread(channel).iter().map(|e| e.seq).collect()
    }

    fn earlier(fx: &mut Fx, channel: Uuid) {
        fx.mgr
            .fetch_earlier(fx.id, UploadTarget::Channel(channel))
            .unwrap();
    }

    /// Opening a community loaded every channel from its first message, one
    /// 200-message page per poll: 25 s for 20,000 messages, oldest first.
    #[test]
    fn a_thread_opens_on_its_newest_page_and_goes_back_on_request() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let all = stored(channel, me, 1..=450);

        fx.respond(general(channel));
        assert_eq!(serve_history(&mut fx, channel, &all, false), 1);
        assert_eq!(seqs(&fx, channel), (251..=450).collect::<Vec<_>>());
        assert_eq!(fx.conn().earlier_messages(channel), 250);
        assert_eq!(fx.conn().thread_total(channel), 450, "unread counts all");

        earlier(&mut fx, channel);
        earlier(&mut fx, channel); // a second click asks nothing more
        assert_eq!(serve_history(&mut fx, channel, &all, false), 1);
        assert_eq!(seqs(&fx, channel), (51..=450).collect::<Vec<_>>());

        earlier(&mut fx, channel);
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(seqs(&fx, channel), (1..=450).collect::<Vec<_>>());
        assert_eq!(fx.conn().earlier_messages(channel), 0);
        earlier(&mut fx, channel);
        assert!(fx.sent().is_empty(), "nothing earlier is left to ask for");
    }

    /// A server that does not know `NEWEST_PAGE` answers it with nothing. The
    /// thread must still load, and an empty channel must not loop.
    #[test]
    fn an_older_server_is_paged_from_the_start() {
        for total in [0, 450] {
            let (mut fx, me) = Fx::joined();
            let channel = Uuid::new_v4();
            let all = stored(channel, me, 1..=total);
            fx.respond(general(channel));
            assert!(serve_history(&mut fx, channel, &all, true) <= 5);
            assert_eq!(fx.conn().thread_total(channel), total as usize);
            assert_eq!(fx.conn().earlier_messages(channel), 0);
        }
    }

    /// An earlier page cut for size is completed before it is shown: a thread
    /// with a hole in it would look like those messages never existed.
    #[test]
    fn an_earlier_page_cut_for_size_leaves_no_gap() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let long = "x".repeat(60 * 1024);
        let mut all = stored(channel, me, 1..=400);
        for env in &mut all[..200] {
            env.payload = MessagePayload::Text(long.clone());
        }
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);

        earlier(&mut fx, channel);
        let first = fx.sent().remove(0);
        let PartyRequest::FetchHistory { since_seq, .. } = first else {
            panic!("{first:?}")
        };
        let cut = take_history_page(all.iter().filter(|e| e.seq > since_seq));
        assert!(cut.last().unwrap().seq < 200, "the page must be cut short");
        fx.respond(PartyResponse::History(cut));
        assert_eq!(seqs(&fx, channel)[0], 201, "a partial page was shown");
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(seqs(&fx, channel), (1..=400).collect::<Vec<_>>());
    }

    /// A server that answers every request with the same page kept the client
    /// asking, and adding up to 4 MiB to its memory, for as long as it liked.
    #[test]
    fn a_server_that_repeats_a_page_does_not_keep_us_asking() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let all = stored(channel, me, 1..=450);
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);

        earlier(&mut fx, channel);
        let repeated = all[50..100].to_vec();
        let mut asked = 0;
        while !fx.sent().is_empty() {
            asked += 1;
            assert!(asked < 5, "still asking");
            fx.respond(PartyResponse::History(repeated.clone()));
        }
        assert_eq!(seqs(&fx, channel).len(), 250);

        // The same going forward, and a sequence number at the very end.
        let full = all[..200].to_vec();
        for _ in 0..3 {
            fx.respond(PartyResponse::History(full.clone()));
        }
        fx.sent();
        fx.respond(PartyResponse::History(full));
        assert!(fx.sent().is_empty(), "still asking");
        earlier(&mut fx, channel);
        let mut last = all[0].clone();
        last.seq = u64::MAX;
        fx.respond(PartyResponse::History(vec![last]));
    }

    /// Back after missing more than a page: what was loaded before the drop no
    /// longer touches the newest page, so it goes until the reader goes back.
    #[test]
    fn a_long_absence_leaves_no_gap_in_the_thread() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let all = stored(channel, me, 1..=700);
        let conn = fx.conn_mut();
        conn.messages.insert(channel, all[..100].to_vec());

        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(seqs(&fx, channel), (501..=700).collect::<Vec<_>>());

        // A short absence keeps what was there.
        let (mut fx, _) = Fx::joined();
        let conn = fx.conn_mut();
        conn.messages.insert(channel, all[..600].to_vec());
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(seqs(&fx, channel), (1..=700).collect::<Vec<_>>());
    }

    /// A deletion reaches a message wherever it is: on screen, in a page still
    /// being fetched, or not loaded, where it must not show up as a new one.
    #[test]
    fn a_deletion_blanks_the_message_it_names_and_adds_none() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let mut all = stored(channel, me, 1..=450);
        let gone = |seq| envelope(channel, me, seq, DELETED_MESSAGE_TEXT);
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);

        fx.respond(PartyResponse::Message(gone(10)));
        fx.respond(PartyResponse::Message(gone(300)));
        assert_eq!(seqs(&fx, channel), (251..=450).collect::<Vec<_>>());
        let blanked = |fx: &Fx| -> Vec<u64> {
            let thread = fx.thread(channel).iter();
            thread.filter(|e| e.is_deleted()).map(|e| e.seq).collect()
        };
        assert_eq!(blanked(&fx), vec![300]);

        // Half of the earlier page is here when one of its messages goes.
        earlier(&mut fx, channel);
        fx.sent();
        fx.respond(PartyResponse::History(all[50..150].to_vec()));
        fx.respond(PartyResponse::Message(gone(60)));
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(seqs(&fx, channel), (51..=450).collect::<Vec<_>>());
        assert_eq!(blanked(&fx), vec![60, 300]);

        // Deleted while we were away: only the page after the reconnect says so.
        all[399] = gone(400);
        fx.conn_mut().history_requested.clear();
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(blanked(&fx), vec![60, 300, 400]);
        assert_eq!(fx.conn().deletions_seen, 2);
    }

    /// Retention removes a thread's first messages: asking for them settles
    /// that there is nothing earlier, and the button goes away.
    #[test]
    fn a_pruned_thread_stops_offering_earlier_messages() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let all = stored(channel, me, 500..=600);
        fx.respond(general(channel));
        serve_history(&mut fx, channel, &all, false);
        assert!(fx.conn().earlier_messages(channel) > 0);
        earlier(&mut fx, channel);
        serve_history(&mut fx, channel, &all, false);
        assert_eq!(fx.conn().earlier_messages(channel), 0);
        assert_eq!(seqs(&fx, channel), (500..=600).collect::<Vec<_>>());
    }

    fn asked_for_history_since(fx: &mut Fx, channel: Uuid, since: u64) -> bool {
        fx.sent().into_iter().any(|r| {
            matches!(r, PartyRequest::FetchHistory { channel: c, since_seq }
                if c == channel && since_seq == since)
        })
    }

    /// A later page merges into the earlier one, and a full page asks for more.
    #[test]
    fn history_pages_are_merged_and_continued() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();
        let batch = MAX_HISTORY_BATCH as u64;

        let page = (1..=batch)
            .map(|seq| envelope(channel, me, seq, &format!("m{seq}")))
            .collect();
        fx.respond(PartyResponse::History(page));
        assert_eq!(fx.thread(channel).len(), MAX_HISTORY_BATCH);
        assert!(
            asked_for_history_since(&mut fx, channel, batch),
            "a full page must be followed by the next one"
        );

        let tail = envelope(channel, me, batch + 1, "tail");
        fx.respond(PartyResponse::History(vec![tail]));
        assert_eq!(
            fx.thread(channel).len(),
            MAX_HISTORY_BATCH + 1,
            "a later page must not throw away the earlier one"
        );
    }

    /// APP-08: the next page was asked for from the highest seq in the
    /// *thread*, not the end of the page just received. A message broadcast
    /// while the first page was on its way (seq 501, say) then made the client
    /// ask for "everything after 501", and 201..=500 were never fetched —
    /// silently, on any busy community.
    #[test]
    fn a_live_message_arriving_first_does_not_skip_history() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();

        let live = MAX_HISTORY_BATCH as u64 * 2 + 101;
        fx.tx
            .send(Incoming::Response(PartyResponse::Message(envelope(
                channel, me, live, "live",
            ))))
            .unwrap();
        let page: Vec<Envelope> = (1..=MAX_HISTORY_BATCH as u64)
            .map(|seq| envelope(channel, me, seq, &format!("m{seq}")))
            .collect();
        fx.tx
            .send(Incoming::Response(PartyResponse::History(page)))
            .unwrap();
        fx.mgr.poll_events();

        let asked: Vec<u64> = std::iter::from_fn(|| fx.out.try_recv().ok())
            .filter_map(|r| match r {
                PartyRequest::FetchHistory {
                    channel: c,
                    since_seq,
                } if c == channel => Some(since_seq),
                _ => None,
            })
            .collect();
        assert_eq!(
            asked,
            vec![MAX_HISTORY_BATCH as u64],
            "the next page must start where this one ended, not after the live message"
        );
    }

    /// A page cut short for *size* is continued; a small short page is the end.
    #[test]
    fn a_page_trimmed_for_size_is_continued() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();

        let long = "x".repeat(60 * 1024);
        let count = (HISTORY_PAGE_BYTES / long.len()) as u64; // ~68: well under 200
        assert!((count as usize) < MAX_HISTORY_BATCH);
        let page = (1..=count)
            .map(|seq| envelope(channel, me, seq, &long))
            .collect();
        fx.respond(PartyResponse::History(page));
        assert!(
            asked_for_history_since(&mut fx, channel, count),
            "a page trimmed for size must be continued"
        );

        let tail = envelope(channel, me, count + 1, "tail");
        fx.respond(PartyResponse::History(vec![tail]));
        assert!(
            fx.out.try_recv().is_err(),
            "a small final page must not be followed by another request"
        );
    }

    /// Seq 0 is the client's "unconfirmed" sentinel; a server must not be able
    /// to plant one and make a refusal retract the wrong row.
    #[test]
    fn a_planted_zero_sequence_envelope_is_ignored() {
        let (mut fx, me) = Fx::joined();
        let channel = Uuid::new_v4();

        fx.respond(PartyResponse::Message(envelope(channel, me, 0, "planted")));
        assert!(
            fx.thread_is_empty(channel),
            "a seq-0 envelope from the server was accepted"
        );

        fx.respond(PartyResponse::History(vec![
            envelope(channel, me, 0, "planted in history"),
            envelope(channel, me, 4, "real"),
        ]));
        let thread = fx.thread(channel);
        assert_eq!(thread.len(), 1, "the planted envelope survived history");
        assert_eq!(thread[0].seq, 4);

        // With nothing planted, our own send is the one the refusal retracts.
        fx.mgr.post(fx.id, channel, "mine".to_string()).unwrap();
        assert_eq!(fx.thread(channel).len(), 2);
        fx.respond(failed(channel, "nope"));
        let thread = fx.thread(channel);
        assert_eq!(thread.len(), 1, "the refusal retracted the wrong message");
        assert_eq!(thread[0].seq, 4, "the server's real message was removed");
    }

    /// A history page re-sorts the thread; replies must still find their rows.
    #[test]
    fn a_history_page_does_not_misdirect_replies_to_pending_sends() {
        let (mut fx, _) = Fx::joined();
        let other = Uuid::new_v4();
        let channel = Uuid::new_v4();

        fx.mgr.post(fx.id, channel, "refused".to_string()).unwrap();
        fx.mgr.post(fx.id, channel, "stored".to_string()).unwrap();
        fx.respond(PartyResponse::History(vec![
            envelope(channel, other, 1, "a"),
            envelope(channel, other, 2, "b"),
        ]));
        fx.respond(failed(channel, "nope"));
        fx.respond(posted(channel, 3));

        let texts: Vec<(u64, String)> = fx
            .thread(channel)
            .iter()
            .map(|e| match &e.payload {
                MessagePayload::Text(t) => (e.seq, t.clone()),
                other => panic!("unexpected payload {other:?}"),
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                (1, "a".to_string()),
                (2, "b".to_string()),
                (3, "stored".to_string())
            ],
            "the refusal and the confirmation reached the wrong messages"
        );
    }

    /// A share shows nothing but must still hold its place in the reply queue.
    #[test]
    fn a_share_reply_is_not_matched_to_a_pending_post() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        fx.mgr
            .share_file(
                fx.id,
                "h".into(),
                Uuid::new_v4(),
                UploadTarget::Channel(channel),
            )
            .unwrap();
        fx.mgr
            .post(fx.id, channel, "after the share".to_string())
            .unwrap();
        fx.respond(posted(channel, 7));
        fx.respond(posted(channel, 8));

        let thread = fx.thread(channel);
        assert_eq!(thread.len(), 1);
        assert_eq!(thread[0].seq, 8, "the share's reply confirmed the post");
    }

    /// A post on a closed connection fails and leaves nothing on screen.
    #[test]
    fn posting_after_the_connection_closed_shows_nothing() {
        let (fx, _) = Fx::joined();
        let Fx {
            mut mgr, id, out, ..
        } = fx;
        let channel = Uuid::new_v4();
        drop(out);
        assert!(mgr.post(id, channel, "into the void".into()).is_err());
        assert!(
            mgr.server(id)
                .unwrap()
                .messages
                .get(&channel)
                .is_none_or(|t| t.is_empty()),
            "an unsent post was left on screen"
        );
    }

    #[test]
    fn a_refused_send_is_taken_back_off_the_screen() {
        let (mut fx, _) = Fx::joined();
        let channel = Uuid::new_v4();
        fx.mgr.post(fx.id, channel, "first".to_string()).unwrap();
        fx.mgr.post(fx.id, channel, "second".to_string()).unwrap();
        assert_eq!(fx.thread(channel).len(), 2);

        // The server accepts the first and refuses the second, in order.
        fx.respond(posted(channel, 7));
        fx.respond(failed(channel, "this channel is locked"));

        let msgs = fx.thread(channel);
        assert_eq!(msgs.len(), 1, "the refused message must be removed");
        assert_eq!(msgs[0].seq, 7, "the accepted one keeps its real sequence");
        assert!(fx
            .conn()
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("locked")));
    }

    #[tokio::test]
    async fn a_download_whose_bytes_match_is_delivered() {
        let mut fx = Fx::new();
        let data = b"the real file".to_vec();
        let hash = blob_hash(&data);
        let rx = fx.download(&hash);
        fx.respond(PartyResponse::FileData {
            hash,
            data: data.clone(),
        });
        assert_eq!(rx.await.unwrap().unwrap(), data);
    }

    /// A connection that dies without a word is noticed: a question after
    /// some silence, then the end if it is not answered — and not before,
    /// when it is.
    #[test]
    fn a_silent_server_is_probed_then_given_up_on() {
        let (mut fx, _) = Fx::joined();
        fx.conn_mut().status = PartyStatus::Joined;
        fx.conn_mut().rejoin_known = true;
        let start = std::time::Instant::now();
        let at = |s: u64| start + std::time::Duration::from_secs(s);
        fx.mgr.poll_events_at(at(10));
        assert!(fx.sent().is_empty(), "a quiet minute costs nothing yet");
        fx.mgr.poll_events_at(at(25));
        assert!(matches!(fx.sent()[..], [PartyRequest::ListChannels]));
        // Answered: alive.
        fx.tx
            .send(Incoming::Response(PartyResponse::Channels(Vec::new())))
            .unwrap();
        fx.mgr.poll_events_at(at(26));
        fx.mgr.poll_events_at(at(40));
        assert!(fx.sent().is_empty());
        // Asked again, and nothing comes back.
        fx.mgr.poll_events_at(at(50));
        assert_eq!(fx.sent().len(), 1);
        fx.mgr.poll_events_at(at(80));
        assert_eq!(fx.conn().status, PartyStatus::Joined);
        fx.mgr.poll_events_at(at(95));
        assert_eq!(fx.conn().status, PartyStatus::Disconnected);
        assert!(fx.conn().reconnect_pending());
        assert!(fx
            .mgr
            .post(fx.id, Uuid::new_v4(), "into the void".into())
            .is_err());
    }

    /// An upload queued ahead of the probe is progress, not silence.
    #[test]
    fn an_upload_in_progress_keeps_the_connection() {
        let (mut fx, _) = Fx::joined();
        fx.conn_mut().status = PartyStatus::Joined;
        let start = std::time::Instant::now();
        for s in (0..600).step_by(10) {
            fx.conn().pulse.written.fetch_add(1, Ordering::Relaxed);
            fx.mgr
                .poll_events_at(start + std::time::Duration::from_secs(s));
        }
        assert_eq!(fx.conn().status, PartyStatus::Joined);
    }

    /// Texts in flight at the drop: one was stored and only its confirmation
    /// was lost, the other never arrived. The first must not be doubled, the
    /// second must not vanish.
    #[test]
    fn texts_in_flight_at_a_drop_are_settled_by_the_history() {
        let (mut old, me) = Fx::joined();
        let general_id = Uuid::new_v4();
        old.respond(general(general_id));
        // Said before too: a stored copy known at the drop settles nothing.
        old.respond(PartyResponse::Message(envelope(general_id, me, 1, "lost")));
        for text in ["stored", "lost"] {
            old.mgr.post(old.id, general_id, text.into()).unwrap();
        }
        old.send_file(general_id, "photo.png", vec![1, 2, 3])
            .unwrap();

        let (mut fx, _) = Fx::joined();
        fx.conn_mut().member_id = Some(me);
        let mut dropped = old.mgr.servers.remove(&old.id).unwrap();
        fx.conn_mut().messages = std::mem::take(&mut dropped.messages);
        fx.conn_mut().inherit_unanswered(&mut dropped);
        assert_eq!(fx.thread(general_id).len(), 3, "the texts stay on screen");
        assert_eq!(fx.conn().last_error.as_deref(), Some(FILE_IN_DOUBT));

        fx.respond(general(general_id));
        // Asked from the last message known at the drop, not for the newest page:
        // in a busy channel the stored copy may already be further back.
        let sent = fx.sent();
        assert!(
            matches!(&sent[..], [PartyRequest::FetchHistory { since_seq: 1, .. }]),
            "{sent:?}"
        );
        fx.respond(PartyResponse::History(vec![
            envelope(general_id, me, 1, "lost"),
            envelope(general_id, me, 2, "stored"),
        ]));
        let sent = fx.sent();
        assert!(
            matches!(&sent[..], [PartyRequest::PostMessage { text, .. }] if text == "lost"),
            "{sent:?}"
        );
        assert_eq!(fx.thread(general_id).len(), 3);
        fx.respond(posted(general_id, 3));
        assert!(fx.thread(general_id).iter().all(|e| e.seq != 0));
    }
    /// Stored, then deleted by a moderator while we were away: posting it again
    /// would undo the deletion.
    #[test]
    fn a_text_in_doubt_that_was_deleted_is_not_sent_again() {
        let (mut old, me) = Fx::joined();
        let general_id = Uuid::new_v4();
        old.respond(general(general_id));
        old.mgr.post(old.id, general_id, "rude".into()).unwrap();

        let (mut fx, _) = Fx::joined();
        fx.conn_mut().member_id = Some(me);
        let mut dropped = old.mgr.servers.remove(&old.id).unwrap();
        fx.conn_mut().messages = std::mem::take(&mut dropped.messages);
        fx.conn_mut().inherit_unanswered(&mut dropped);
        fx.respond(general(general_id));
        fx.sent();
        fx.respond(PartyResponse::History(vec![envelope(
            general_id,
            me,
            1,
            DELETED_MESSAGE_TEXT,
        )]));
        assert!(fx.sent().is_empty());
        assert_eq!(fx.thread(general_id).len(), 1);
    }
}
